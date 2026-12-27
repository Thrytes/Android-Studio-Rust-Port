#!/usr/bin/env perl
# Expose all 8 standardized 32-bit virtio-gpu 2D pixel formats supported
# end-to-end by REMU's PixelFormat on the primary DRM plane, translate all 8
# DRM FourCCs to VIRTIO_GPU_FORMAT_*, and accept them in
# virtio_gpu_user_framebuffer_create() (fixes Android drm_hwcomposer
# ABGR8888/XBGR8888 -ENOENT rejections while preserving XR24 behavior).
use strict;
use warnings;

my ($plane_path, $display_path) = @ARGV;
die "usage: $0 <virtgpu_plane.c> <virtgpu_display.c>\n"
    unless defined $plane_path && defined $display_path;

# --- Patch 1: virtgpu_plane.c ---
{
    open my $in, '<', $plane_path or die "open $plane_path: $!\n";
    local $/;
    my $src = <$in>;
    close $in;

    unless ($src =~ /DRM_FORMAT_ABGR8888/) {
        my $old_arr = <<'EOF';
static const uint32_t virtio_gpu_formats[] = {
	DRM_FORMAT_HOST_XRGB8888,
};
EOF
        my $new_arr = <<'EOF';
static const uint32_t virtio_gpu_formats[] = {
	DRM_FORMAT_XRGB8888,
	DRM_FORMAT_ARGB8888,
	DRM_FORMAT_XBGR8888,
	DRM_FORMAT_ABGR8888,
	DRM_FORMAT_BGRX8888,
	DRM_FORMAT_BGRA8888,
	DRM_FORMAT_RGBX8888,
	DRM_FORMAT_RGBA8888,
};
EOF
        my $n1 = ($src =~ s/\Q$old_arr\E/$new_arr/);
        die "expected virtio_gpu_formats[] in $plane_path\n" unless $n1 == 1;

        my $old_sw = <<'EOF';
	case DRM_FORMAT_BGRA8888:
		format = VIRTIO_GPU_FORMAT_A8R8G8B8_UNORM;
		break;
	default:
EOF
        my $new_sw = <<'EOF';
	case DRM_FORMAT_BGRA8888:
		format = VIRTIO_GPU_FORMAT_A8R8G8B8_UNORM;
		break;
	case DRM_FORMAT_ABGR8888:
		format = VIRTIO_GPU_FORMAT_R8G8B8A8_UNORM;
		break;
	case DRM_FORMAT_XBGR8888:
		format = VIRTIO_GPU_FORMAT_R8G8B8X8_UNORM;
		break;
	case DRM_FORMAT_RGBX8888:
		format = VIRTIO_GPU_FORMAT_X8B8G8R8_UNORM;
		break;
	case DRM_FORMAT_RGBA8888:
		format = VIRTIO_GPU_FORMAT_A8B8G8R8_UNORM;
		break;
	default:
EOF
        my $n2 = ($src =~ s/\Q$old_sw\E/$new_sw/);
        die "expected DRM_FORMAT_BGRA8888 switch arm in $plane_path\n" unless $n2 == 1;

        open my $out, '>', $plane_path or die "write $plane_path: $!\n";
        print $out $src;
        close $out;
    }
}

# --- Patch 2: virtgpu_display.c ---
{
    open my $in, '<', $display_path or die "open $display_path: $!\n";
    local $/;
    my $src = <$in>;
    close $in;

    unless ($src =~ /virtio_gpu_translate_format\(mode_cmd->pixel_format\)/) {
        my $old_check = <<'EOF';
	if (mode_cmd->pixel_format != DRM_FORMAT_HOST_XRGB8888 &&
	    mode_cmd->pixel_format != DRM_FORMAT_HOST_ARGB8888)
		return ERR_PTR(-ENOENT);

	/* lookup object associated with res handle */
	obj = drm_gem_object_lookup(file_priv, mode_cmd->handles[0]);
	if (!obj)
		return ERR_PTR(-EINVAL);
EOF
        my $new_check = <<'EOF';
	if (virtio_gpu_translate_format(mode_cmd->pixel_format) == 0) {
		pr_warn_ratelimited("virtio_gpu: fb_create unsupported fmt=%p4cc %ux%u pitch=%u mod=%#llx\n",
				    &mode_cmd->pixel_format, mode_cmd->width,
				    mode_cmd->height, mode_cmd->pitches[0],
				    (unsigned long long)mode_cmd->modifier[0]);
		return ERR_PTR(-ENOENT);
	}

	/* lookup object associated with res handle */
	obj = drm_gem_object_lookup(file_priv, mode_cmd->handles[0]);
	if (!obj) {
		pr_warn_ratelimited("virtio_gpu: fb_create missing gem handle=%u fmt=%p4cc %ux%u pitch=%u off=%u flags=%#x mod=%#llx\n",
				    mode_cmd->handles[0], &mode_cmd->pixel_format,
				    mode_cmd->width, mode_cmd->height,
				    mode_cmd->pitches[0], mode_cmd->offsets[0],
				    mode_cmd->flags,
				    (unsigned long long)mode_cmd->modifier[0]);
		return ERR_PTR(-EINVAL);
	}
EOF
        my $n = ($src =~ s/\Q$old_check\E/$new_check/);
        die "expected fb_create format/handle check in $display_path\n" unless $n == 1;

        open my $out, '>', $display_path or die "write $display_path: $!\n";
        print $out $src;
        close $out;
    }
}
