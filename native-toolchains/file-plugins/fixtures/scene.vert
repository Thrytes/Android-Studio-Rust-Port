struct Light { vec3 dir; };
layout(binding = 0) uniform mat4 matrix;
void main() { gl_Position = matrix * vec4(1.0); }
// void fake() {}
