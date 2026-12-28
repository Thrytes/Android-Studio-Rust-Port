struct Camera { pos: vec4f }
@group(0) @binding(0) var<uniform> camera: Camera;
@vertex fn draw() -> @builtin(position) vec4f { return camera.pos; }
// fn fake()
