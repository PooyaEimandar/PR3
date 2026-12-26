static const unsigned char shader_src[] =
    "@group(0) @binding(0) var<storage,read> x : array<f32>;\n"
    "@group(0) @binding(1) var<storage,read> y : array<f32>;\n"
    "@group(0) @binding(2) var<storage,read_write> z : array<f32>;\n"
    "@compute @workgroup_size(256)\n"
    "fn main(@builtin(global_invocation_id) gid : vec3<u32>) {\n"
    "  let i = gid.x;\n"
    "  if (i >= arrayLength(&x)) { return; }\n"
    "  z[i] = 2.0 * x[i] + y[i];\n"
    "}\n";

extern void launch(const char* shader, unsigned byte_len, unsigned groups);

void run(unsigned n) {
    if (n == 0u) return;
    unsigned groups = (n + 255u) / 256u;
    launch((const char*)shader_src, sizeof(shader_src) - 1u, groups);
}
