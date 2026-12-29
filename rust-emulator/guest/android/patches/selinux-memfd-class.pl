#!/usr/bin/env perl
# Backport SELinux memfd_class policy capability (POLICYDB_CAP_MEMFD_CLASS = 13)
# and SECCLASS_MEMFD_FILE labeling for Linux 6.12.123 so Android 17's enforcing
# SELinux policy labels memfd_create() objects with tclass=memfd_file and the
# allocating process SID instead of generic tmpfs:file.
#
# This does NOT bypass SELinux: Android 17's own plat_sepolicy.cil and
# vendor_sepolicy.cil rules for memfd_file remain strictly enforced.
use strict;
use warnings;

my $kdir = shift @ARGV or die "usage: $0 <linux-src-dir>\n";

sub slurp {
    my ($path) = @_;
    local $/;
    open my $fh, '<', $path or die "open $path: $!\n";
    my $data = <$fh>;
    close $fh;
    return $data;
}

sub spew {
    my ($path, $data) = @_;
    open my $fh, '>', $path or die "write $path: $!\n";
    print $fh $data;
    close $fh;
}

# 1. security/selinux/include/policycap.h
my $pch = "$kdir/security/selinux/include/policycap.h";
my $src = slurp($pch);
if (index($src, 'POLICYDB_CAP_MEMFD_CLASS') < 0) {
    my $n = ($src =~ s{(POLICYDB_CAP_USERSPACE_INITIAL_CONTEXT,\s*\n)}{$1\tPOLICYDB_CAP_NETLINK_XPERM,\n\tPOLICYDB_CAP_NETIF_WILDCARD,\n\tPOLICYDB_CAP_GENFS_SECLABEL_WILDCARD,\n\tPOLICYDB_CAP_FUNCTIONFS_SECLABEL,\n\tPOLICYDB_CAP_MEMFD_CLASS,\n});
    die "policycap.h anchor not found\n" if $n != 1;
    spew($pch, $src);
    print "patched $pch\n";
} else {
    print "$pch already patched\n";
}

# 2. selinux_policycap_names array (locate dynamically across security/selinux/)
my $found_names = 0;
for my $cand (glob("$kdir/security/selinux/*.c $kdir/security/selinux/ss/*.c $kdir/security/selinux/include/*.h")) {
    my $csrc = slurp($cand);
    next unless $csrc =~ /\bselinux_policycap_names\s*\[[^\]]*\]\s*=/;
    $found_names = 1;
    if (index($csrc, '"memfd_class"') < 0) {
        my $n = ($csrc =~ s{("userspace_initial_context"\s*,?\s*\n)}{"userspace_initial_context",\n\t"netlink_xperm",\n\t"netif_wildcard",\n\t"genfs_seclabel_wildcard",\n\t"functionfs_seclabel",\n\t"memfd_class",\n});
        die "policycap_names anchor not found in $cand\n" if $n != 1;
        spew($cand, $csrc);
        print "patched $cand\n";
    } else {
        print "$cand already patched\n";
    }
    last;
}
die "selinux_policycap_names definition not found\n" unless $found_names;

# 3. security/selinux/include/security.h
my $sech = "$kdir/security/selinux/include/security.h";
$src = slurp($sech);
if (index($src, 'selinux_policycap_memfd_class') < 0) {
    my $n = ($src =~ s!(static inline bool selinux_policycap_userspace_initial_context\(void\)\s*\{[^}]*\}\n)!$1\nstatic inline bool selinux_policycap_memfd_class(void)\n{\n\treturn READ_ONCE(selinux_state.policycap[POLICYDB_CAP_MEMFD_CLASS]);\n}\n!s);
    die "security.h selinux_policycap_userspace_initial_context anchor not found\n" if $n != 1;
    spew($sech, $src);
    print "patched $sech\n";
} else {
    print "$sech already patched\n";
}

# 4. security/selinux/include/classmap.h
my $cmh = "$kdir/security/selinux/include/classmap.h";
$src = slurp($cmh);
if (index($src, '"memfd_file"') < 0) {
    my $n = ($src =~ s!(\{\s*"user_namespace",\s*\{\s*"create",\s*NULL\s*\}\s*\},\s*\n)!$1\t{ "memfd_file",\n\t  { COMMON_FILE_PERMS, "execute_no_trans", "entrypoint", NULL } },\n!);
    die "classmap.h user_namespace anchor not found\n" if $n != 1;
    spew($cmh, $src);
    print "patched $cmh\n";
} else {
    print "$cmh already patched\n";
}

# 5. security/selinux/hooks.c
my $hk = "$kdir/security/selinux/hooks.c";
$src = slurp($hk);
if (index($src, 'selinux_policycap_memfd_class()') < 0) {
    if (index($src, '<linux/magic.h>') < 0) {
        my $ni = ($src =~ s{(#include\s+<linux/[^\n]+>\s*\n)}{$1#include <linux/magic.h>\n});
        die "hooks.c linux include anchor not found\n" if $ni != 1;
    }
    my $n = ($src =~ s!(static void selinux_d_instantiate\(struct dentry \*(\w+),\s*struct inode \*(\w+)\)\s*\{\s*\n)!
        my ($hdr, $dent, $ino) = ($1, $2, $3);
        $hdr . "\tif (selinux_policycap_memfd_class() && $dent && $ino &&\n"
             . "\t    IS_ROOT($dent) && $ino->i_sb &&\n"
             . "\t    $ino->i_sb->s_magic == TMPFS_MAGIC &&\n"
             . "\t    $dent->d_name.len >= 6 &&\n"
             . "\t    strncmp($dent->d_name.name, \"memfd:\", 6) == 0) {\n"
             . "\t\tstruct inode_security_struct *isec = selinux_inode($ino);\n"
             . "\t\tisec->sclass = SECCLASS_MEMFD_FILE;\n"
             . "\t\tisec->sid = current_sid();\n"
             . "\t\tisec->initialized = LABEL_INITIALIZED;\n"
             . "\t\treturn;\n"
             . "\t}\n";
    !e);
    die "hooks.c selinux_d_instantiate anchor not found\n" if $n != 1;
    spew($hk, $src);
    print "patched $hk\n";
} else {
    print "$hk already patched\n";
}
