//! Manual x64 C bindings to host/include/gfxstream/virtio-gpu-gfxstream-renderer.h
//! 0.1.2 at f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5. Only used exports.
use std::ffi::{c_char, c_void, CStr};
use windows_sys::Win32::Foundation::FARPROC;

macro_rules! layout {
    ($name:ident,$size:literal,$align:literal,{$($field:ident:$ty:ty),+})=>{
        #[repr(C)]
        #[derive(Default)]
        pub(super) struct $name {$(pub $field:$ty),+}
        const _: () = {
            assert!(size_of::<$name>()==$size);
            assert!(align_of::<$name>()==$align);
        };
    }
}
layout!(Param,16,8,{key:u64,value:u64});
layout!(Fence,24,8,{flags:u32,id:u64,ctx:u32,ring:u8});
layout!(DebugMessage,16,8,{kind:u32,message:*const c_char});
layout!(Handle,16,8,{os_handle:i64,kind:u32});
layout!(Command,32,8,{ctx:u32,size:u32,cmd:*mut u8,count:u32,fences:*mut Handle});
layout!(Iov,16,8,{base:*mut c_void,len:usize});
layout!(Region,24,4,{x:u32,y:u32,z:u32,w:u32,h:u32,d:u32});
layout!(Create,44,4,{handle:u32,target:u32,format:u32,bind:u32,width:u32,height:u32,depth:u32,array_size:u32,last_level:u32,nr_samples:u32,flags:u32});
layout!(Blob,24,8,{mem:u32,flags:u32,id:u64,size:u64});
layout!(DeviceId,32,1,{device:[u8;16],driver:[u8;16]});
layout!(VulkanInfo,36,4,{memory_index:u32,id:DeviceId});

pub(super) type FenceCallback = unsafe extern "C" fn(*mut c_void, *mut Fence);
pub(super) type DebugCallback = unsafe extern "C" fn(*mut c_void, *mut DebugMessage);

macro_rules! exports {
    ($($name:ident($($arg:ty),*) $(->$ret:ty)?;)+)=>{
        pub(super) struct Api {
            _thread: std::marker::PhantomData<std::rc::Rc<()>>,
            $(pub $name:unsafe extern "C" fn($($arg),*) $(->$ret)?,)+
        }
        impl Api {
            #[cfg(test)]
            pub(super) fn mock()->Self{
                Self{
                    _thread:std::marker::PhantomData,
                    $($name:{
                        unsafe extern "C" fn stub($(_:$arg),*) $(->$ret)? { Default::default() }
                        stub
                    },)+
                }
            }
            /// Resolver must return the named entry from the pinned, resident DLL or None.
            pub(super) unsafe fn resolve(mut lookup:impl FnMut(&CStr)->FARPROC)->Result<Self,String>{
                Ok(Self{
                    _thread: std::marker::PhantomData,
                    $($name:{
                        let name=CStr::from_bytes_with_nul(concat!("stream_renderer_",stringify!($name),"\0").as_bytes()).unwrap();
                        let address=lookup(name).ok_or_else(||format!("missing export {name:?}"))?;
                        // SAFETY: the resolver contract and the pinned C declarations above
                        // give the exact signature. FARPROC erases argument and return types.
                        unsafe {std::mem::transmute::<unsafe extern "system" fn()->isize,unsafe extern "C" fn($($arg),*) $(->$ret)?>(address)}
                    },)+
                })
            }
        }
    }
}
exports! {
 init(*mut Param,u64)->i32;
 teardown();
 get_cap_set(u32,*mut u32,*mut u32);
 fill_caps(u32,u32,*mut c_void);
 context_create(u32,u32,*const c_char,u32)->i32;
 context_destroy(u32);
 resource_create(*mut Create,*mut Iov,u32)->i32;
 resource_unref(u32);
 resource_attach_iov(i32,*mut Iov,i32)->i32;
 resource_detach_iov(i32,*mut *mut Iov,*mut i32);
 ctx_attach_resource(i32,i32);
 ctx_detach_resource(i32,i32);
 submit_cmd(*mut Command)->i32;
 create_blob(u32,u32,*const Blob,*const Iov,u32,*const Handle)->i32;
 resource_map(u32,*mut *mut c_void,*mut u64)->i32;
 resource_unmap(u32)->i32;
 resource_map_info(u32,*mut u32)->i32;
 vulkan_info(u32,*mut VulkanInfo)->i32;
 create_fence(*const Fence)->i32;
 transfer_write_iov(u32,u32,i32,u32,u32,*mut Region,u64,*mut Iov,u32)->i32;
 transfer_read_iov(u32,u32,u32,u32,u32,*mut Region,u64,*mut Iov,i32)->i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offsets() {
        use std::mem::offset_of;
        assert_eq!(offset_of!(Fence, id), 8);
        assert_eq!(offset_of!(Fence, ring), 20);
        assert_eq!(offset_of!(Command, fences), 24);
        assert_eq!(offset_of!(VulkanInfo, id), 4);
        assert_eq!(offset_of!(DebugMessage, message), 8);
    }
    #[test]
    fn missing_export() {
        // SAFETY: the resolver returns no addresses.
        let err = unsafe { Api::resolve(|_| None) }.err().unwrap();
        assert!(err.contains("stream_renderer_init"));
    }
}
