// Compile only, with ClangCL x64 and the pinned upstream host include directories.
// Mirror crates/remu-gfxstream/src/ffi.rs, including C function pointer types.
#include <gfxstream/virtio-gpu-gfxstream-renderer.h>
#include <virtgpu_gfxstream_protocol.h>

static_assert(STREAM_RENDERER_VERSION_MAJOR == 0 && STREAM_RENDERER_VERSION_MINOR == 1 &&
              STREAM_RENDERER_VERSION_PATCH == 2);
#define LAYOUT(T, N, A) static_assert(sizeof(T) == N && alignof(T) == A)
LAYOUT(stream_renderer_param, 16, 8);
LAYOUT(stream_renderer_fence, 24, 8);
LAYOUT(stream_renderer_debug, 16, 8);
LAYOUT(stream_renderer_handle, 16, 8);
LAYOUT(stream_renderer_command, 32, 8);
LAYOUT(iovec, 16, 8);
LAYOUT(stream_renderer_box, 24, 4);
LAYOUT(stream_renderer_resource_create_args, 44, 4);
LAYOUT(struct stream_renderer_create_blob, 24, 8);
LAYOUT(stream_renderer_device_id, 32, 1);
LAYOUT(struct stream_renderer_vulkan_info, 36, 4);
LAYOUT(gfxstream::vulkanCapset, 120, 4);
static_assert(offsetof(gfxstream::vulkanCapset, ringSize) == 4);
static_assert(offsetof(gfxstream::vulkanCapset, bufferSize) == 8);
static_assert(offsetof(gfxstream::vulkanCapset, blobAlignment) == 20);
static_assert(offsetof(gfxstream::vulkanCapset, hasGuestCapabilities) == 112);
static_assert(offsetof(gfxstream::vulkanCapset, hasAsyncResets) == 116);
LAYOUT(gfxstream::gfxstreamContextCreate, 8, 4);
LAYOUT(gfxstream::gfxstreamContextPing, 8, 4);
static_assert(GFXSTREAM_CONTEXT_CREATE == 0x1001 && GFXSTREAM_CONTEXT_PING == 0x1002);
#include <address_space/include/gfxstream/host/ring_buffer.h>
static_assert(offsetof(ring_buffer, write_pos) == 8);
static_assert(offsetof(ring_buffer, read_pos) == 64);
static_assert(offsetof(ring_buffer, buf) == 128 && RING_BUFFER_SIZE == 2048);
static_assert(offsetof(ring_buffer, config) == 2180);
LAYOUT(gfxstream::glesCapset, 16, 4);
LAYOUT(gfxstream::composerCapset, 16, 4);
static_assert(offsetof(stream_renderer_fence, fence_id) == 8);
static_assert(offsetof(stream_renderer_fence, ring_idx) == 20);
static_assert(offsetof(stream_renderer_command, fences) == 24);
static_assert(offsetof(struct stream_renderer_vulkan_info, device_id) == 4);
static_assert(offsetof(stream_renderer_debug, message) == 8);
static_assert(GFXSTREAM_PLACEHOLDER_COMMAND_VK == 0xf002);
static_assert(__is_same(stream_renderer_fence_callback, void (__cdecl *)(void*, stream_renderer_fence*)));
static_assert(__is_same(stream_renderer_debug_callback, void (__cdecl *)(void*, stream_renderer_debug*)));
using U = uint32_t;
using I = int32_t;
#define API(F, R, ...) static_assert(__is_same(decltype(&stream_renderer_##F), R (__cdecl *)(__VA_ARGS__)))
API(init, I, stream_renderer_param*, uint64_t);
API(teardown, void, void);
API(get_cap_set, void, U, U*, U*);
API(fill_caps, void, U, U, void*);
API(context_create, I, U, U, const char*, U);
API(context_destroy, void, U);
API(resource_create, I, stream_renderer_resource_create_args*, iovec*, U);
API(resource_unref, void, U);
API(resource_attach_iov, I, I, iovec*, I);
API(resource_detach_iov, void, I, iovec**, I*);
API(ctx_attach_resource, void, I, I);
API(ctx_detach_resource, void, I, I);
API(submit_cmd, I, stream_renderer_command*);
API(create_blob, I, U, U, const struct stream_renderer_create_blob*, const iovec*, U, const stream_renderer_handle*);
API(resource_map, I, U, void**, uint64_t*);
API(resource_unmap, I, U);
API(resource_map_info, I, U, U*);
API(vulkan_info, I, U, struct stream_renderer_vulkan_info*);
API(create_fence, I, const stream_renderer_fence*);
API(transfer_write_iov, I, U, U, I, U, U, stream_renderer_box*, uint64_t, iovec*, U);
API(transfer_read_iov, I, U, U, U, U, U, stream_renderer_box*, uint64_t, iovec*, I);
