pub struct Widget {
    name: String,
}

pub fn render_widget(widget: &Widget) -> String {
    let label = widget.name.clone();
    println!("{}", label);
    label
}

pub const MAX_WIDGETS: usize = 8;
