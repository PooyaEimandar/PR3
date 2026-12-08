use std::time::Instant;
#[cfg(not(feature = "wasmtime"))]
use wasmi as vm;
#[cfg(feature = "wasmtime")]
use wasmtime as vm;

fn median(mut samples: Vec<u128>) -> u128 {
    samples.sort_unstable();
    samples[samples.len() / 2]
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let wasm = std::fs::read(args.get(1).expect("pass the path of the guest .wasm")).unwrap();
    let bytes: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    let text: Vec<u8> = b"amber and cedar grow here. "
        .iter()
        .copied()
        .cycle()
        .take(4096)
        .collect();
    let reference = |scans: usize| {
        bytes
            .iter()
            .cycle()
            .take(bytes.len() * scans)
            .fold(2166136261u32, |h, &b| {
                (h ^ u32::from(b)).wrapping_mul(16777619)
            })
    };
    let mut cold = vec![];
    let mut small = vec![];
    let mut heavy = vec![];
    let mut scores = vec![];
    for _ in 0..31 {
        let start = Instant::now();
        let mut config = vm::Config::default();
        config.consume_fuel(true);
        #[cfg(feature = "wasmtime")]
        if args.get(2).is_some_and(|arg| arg == "pulley") {
            config.target("pulley64").unwrap();
        }
        #[cfg(not(feature = "wasmtime"))]
        let engine = vm::Engine::new(&config);
        #[cfg(feature = "wasmtime")]
        let engine = vm::Engine::new(&config).unwrap();
        let module = vm::Module::new(&engine, wasm.as_slice()).unwrap();
        let mut store = vm::Store::new(&engine, ());
        store.set_fuel(1_000_000_000).unwrap();
        let linker = vm::Linker::<()>::new(&engine);
        #[cfg(not(feature = "wasmtime"))]
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        #[cfg(feature = "wasmtime")]
        let instance = linker.instantiate(&mut store, &module).unwrap();
        let guest_buffer = instance
            .get_typed_func::<(), i32>(&mut store, "buffer")
            .unwrap();
        let score = instance
            .get_typed_func::<i32, i32>(&mut store, "score")
            .unwrap();
        let address = guest_buffer.call(&mut store, ()).unwrap() as usize;
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        memory.write(&mut store, address, &text).unwrap();
        let first = score.call(&mut store, 4096).unwrap();
        cold.push(start.elapsed().as_nanos());
        assert_eq!(first, 2);
        let start = Instant::now();
        let next = score.call(&mut store, 4096).unwrap();
        scores.push(start.elapsed().as_nanos());
        assert_eq!(next, 2);
        let digest = instance
            .get_typed_func::<(i32, i32), i32>(&mut store, "digest")
            .unwrap();
        memory.write(&mut store, address, &bytes).unwrap();
        for (scans, times) in [(1, &mut small), (256, &mut heavy)] {
            let start = Instant::now();
            let actual = digest.call(&mut store, (4096, scans)).unwrap() as u32;
            times.push(start.elapsed().as_nanos());
            assert_eq!(actual, reference(scans as usize));
        }
        store.set_fuel(8).unwrap();
        assert!(digest.call(&mut store, (4096, 256)).is_err());
    }
    println!(
        "first_score_ns={} warm_score_ns={} warm_4k_ns={} warm_1m_ns={} digest_4k={:08x} digest_1m={:08x}",
        median(cold),
        median(scores),
        median(small),
        median(heavy),
        reference(1),
        reference(256)
    );
}
