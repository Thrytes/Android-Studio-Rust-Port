#!/usr/bin/env perl
# Raise hvc_console limits so virtio-console multiport devices can expose
# /dev/hvc0..hvc31 (Cuttlefish maps sensors control/data to /dev/hvc18..19).
use strict;
use warnings;

my $path = shift @ARGV or die "usage: $0 <drivers/tty/hvc/hvc_console.h>\n";
open my $in, '<', $path or die "open $path: $!\n";
local $/;
my $src = <$in>;
close $in;

if ($src =~ /^#define MAX_NR_HVC_CONSOLES\s+32\b/m &&
    $src =~ /^#define HVC_ALLOC_TTY_ADAPTERS\s+32\b/m) {
    exit 0;
}

my $n1 = ($src =~ s/^(#define MAX_NR_HVC_CONSOLES\s+)16\b/${1}32/m);
my $n2 = ($src =~ s/^(#define HVC_ALLOC_TTY_ADAPTERS\s+)8\b/${1}32/m);

die "expected MAX_NR_HVC_CONSOLES 16 in $path\n" unless $n1 == 1;
die "expected HVC_ALLOC_TTY_ADAPTERS 8 in $path\n" unless $n2 == 1;

open my $out, '>', $path or die "write $path: $!\n";
print $out $src;
close $out;
