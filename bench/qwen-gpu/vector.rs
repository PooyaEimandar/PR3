extern "C" {
    fn launch(shader: *const u8, byte_len: u32, groups: u32);
}

const WGSL: &[u8] = b"@group(0) @binding(0) var<storage, read> x: array<f32>; @group(0) @binding(1) var<storage, read> y: array<f32>; @group(0) @binding(2) var<storage, read_write> z: array<f32>; @compute @workgroup_size(256) fn main(@builtin(global_invocation_id) gid: vec3<u32>) { let i = gid.x; if i >= arrayLength(&x) { return; } z[i] = 2.0 * x[i] + y[i]; }";

#[no_mangle]
pub extern "C" fn run(n: u32) {
    if n == 0 {
        return;
    }
    let groups = (n + 255) / 256;
    unsafe {
        launch(WGSL.as_ptr(), WGSL.len() as u32, groups);
    }
}
