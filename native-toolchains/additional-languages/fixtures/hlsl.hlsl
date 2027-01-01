cbuffer Globals : register(b0) {
  float4x4 mvp;
};

struct VSOutput {
  float4 pos : SV_Position;
};

float4 PSMain() : SV_Target {
  return float4(1.0, 1.0, 1.0, 1.0);
}
