#!/usr/bin/env perl
# Allow dumb buffer ioctls on DRM render nodes so Cuttlefish minigbm allocator
# (which opens /dev/dri/renderD128 under SELinux) can allocate 2D virtio-gpu
# buffers when virgl is disabled.
use strict;
use warnings;

my $path = shift @ARGV or die "usage: $0 <drivers/gpu/drm/drm_ioctl.c>\n";
open my $in, '<', $path or die "open $path: $!\n";
local $/;
my $src = <$in>;
close $in;

if ($src =~ /DRM_IOCTL_DEF\(DRM_IOCTL_MODE_CREATE_DUMB,\s*drm_mode_create_dumb_ioctl,\s*DRM_RENDER_ALLOW\)/ &&
    $src =~ /DRM_IOCTL_DEF\(DRM_IOCTL_MODE_MAP_DUMB,\s*drm_mode_mmap_dumb_ioctl,\s*DRM_RENDER_ALLOW\)/ &&
    $src =~ /DRM_IOCTL_DEF\(DRM_IOCTL_MODE_DESTROY_DUMB,\s*drm_mode_destroy_dumb_ioctl,\s*DRM_RENDER_ALLOW\)/) {
    exit 0;
}

my $n1 = ($src =~ s/(DRM_IOCTL_DEF\(DRM_IOCTL_MODE_CREATE_DUMB,\s*drm_mode_create_dumb_ioctl,\s*)0\)/${1}DRM_RENDER_ALLOW)/);
my $n2 = ($src =~ s/(DRM_IOCTL_DEF\(DRM_IOCTL_MODE_MAP_DUMB,\s*drm_mode_mmap_dumb_ioctl,\s*)0\)/${1}DRM_RENDER_ALLOW)/);
my $n3 = ($src =~ s/(DRM_IOCTL_DEF\(DRM_IOCTL_MODE_DESTROY_DUMB,\s*drm_mode_destroy_dumb_ioctl,\s*)0\)/${1}DRM_RENDER_ALLOW)/);

die "expected 3 dumb ioctl defs in $path (got $n1,$n2,$n3)\n"
    unless $n1 == 1 && $n2 == 1 && $n3 == 1;

open my $out, '>', $path or die "write $path: $!\n";
print $out $src;
close $out;
