//! Embeds the Windows executable icon (Explorer, taskbar, shortcuts).
//! The egui window icon is set separately in application code.

fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/branding/rust-studio.ico");
        res.compile().unwrap();
    }
}
