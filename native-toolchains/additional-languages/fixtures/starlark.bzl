"""Bazel rules for widgets."""

def render_widget(name, srcs):
    """Render a widget."""
    return name

widget_rule = rule(
    implementation = render_widget,
    attrs = {"name": attr.string()},
)
