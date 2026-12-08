//! Native host for reviewed, packaged compute tools. Cache compiled code only.
use std::sync::OnceLock;
use wasmi::{Config, Engine, Linker, Memory, MemoryType, Module, Store};

const CALCULATOR: &[u8] = include_bytes!("../wasm/calculate.wasm");
const FUEL: u64 = 2_000_000;
const BUFFER_BYTES: usize = 512;

fn runtime_error(error: impl std::fmt::Display) -> String {
    format!("Wasm tool failed: {error}")
}

fn compile(bytes: &[u8]) -> Result<Module, String> {
    let mut config = Config::default();
    config.consume_fuel(true);
    config.wasm_multi_memory(false);
    Module::new(&Engine::new(&config), bytes).map_err(runtime_error)
}

fn calculator_module() -> Result<&'static Module, String> {
    static MODULE: OnceLock<Result<Module, String>> = OnceLock::new();
    MODULE
        .get_or_init(|| compile(CALCULATOR))
        .as_ref()
        .map_err(Clone::clone)
}

pub(super) fn particle_scene(seed: u16) -> Result<String, String> {
    static MODULE: OnceLock<Result<Module, String>> = OnceLock::new();
    let module = MODULE
        .get_or_init(|| compile(include_bytes!("../wasm/particles/particles.wasm")))
        .as_ref()
        .map_err(Clone::clone)?;
    invoke(module, seed.to_string().as_bytes(), FUEL)
}

#[cfg(any(test, all(feature = "wasm-maze-test", debug_assertions)))]
pub(crate) fn solve_test_maze(map: &[u8]) -> Result<String, String> {
    let module = compile(include_bytes!("../test/key-maze/key-maze.wasm"))?;
    invoke(&module, map, FUEL)
}

pub(super) fn calculate(expression: &str) -> Result<String, String> {
    if expression.len() > crate::calculator::MAX_LEN {
        return Err(format!(
            "expression is longer than {} characters",
            crate::calculator::MAX_LEN
        ));
    }
    invoke(calculator_module()?, expression.as_bytes(), FUEL)
}

fn invoke(module: &Module, input: &[u8], fuel: u64) -> Result<String, String> {
    let engine = module.engine();
    let mut store = Store::new(engine, ());
    store.set_fuel(fuel).map_err(runtime_error)?;
    // The guest imports only this memory. The cap applies from instantiation onward.
    let memory = Memory::new(&mut store, MemoryType::new(4, Some(32))).map_err(runtime_error)?;
    let mut linker = Linker::new(engine);
    linker
        .define("env", "memory", memory)
        .map_err(runtime_error)?;
    let instance = linker
        .instantiate_and_start(&mut store, module)
        .map_err(runtime_error)?;
    let buffer = instance
        .get_typed_func::<(), u32>(&store, "pr3_buffer_v1")
        .map_err(runtime_error)?;
    let run = instance
        .get_typed_func::<u32, i32>(&store, "pr3_run_v1")
        .map_err(runtime_error)?;
    let offset = buffer.call(&mut store, ()).map_err(runtime_error)? as usize;
    memory
        .write(&mut store, offset, input)
        .map_err(runtime_error)?;
    let written = run
        .call(&mut store, input.len() as u32)
        .map_err(runtime_error)?;
    let length = written.unsigned_abs() as usize;
    if length > BUFFER_BYTES {
        return Err(runtime_error("invalid output length"));
    }
    let mut output = vec![0; length];
    memory
        .read(&store, offset, &mut output)
        .map_err(runtime_error)?;
    let text = String::from_utf8(output).map_err(runtime_error)?;
    if written < 0 { Err(text) } else { Ok(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particle_guest_returns_a_repeatable_scene_for_each_seed() {
        let expected =
            r#"{"version":1,"count":2048,"seed":42,"centers":[[-383,17],[57,-388],[376,240]]}"#;
        assert_eq!(particle_scene(42).unwrap(), expected);
        for seed in [0, u16::MAX] {
            let scene: serde_json::Value =
                serde_json::from_str(&particle_scene(seed).unwrap()).unwrap();
            assert_eq!(scene["seed"], seed);
            assert_eq!(scene["centers"].as_array().unwrap().len(), 3);
        }
    }

    #[test]
    fn maze_guest_finds_a_shortest_route_and_reports_blocked_exits() {
        let map = include_str!("../test/key-maze/map.txt").trim_end();
        let route = solve_test_maze(map.as_bytes()).unwrap();
        assert_eq!(route.len(), 121);
        assert!(route.bytes().all(|step| b"UDLR".contains(&step)));
        assert_eq!(solve_test_maze(b"@A!a").unwrap_err(), "no route");
        assert_eq!(solve_test_maze(b"@.!").unwrap(), "RR");
    }

    #[test]
    fn packaged_module_imports_only_capped_memory_and_recovers_after_fuel_exhaustion() {
        let module = calculator_module().unwrap();
        let imports: Vec<_> = module.imports().collect();
        assert_eq!(imports.len(), 1);
        assert_eq!((imports[0].module(), imports[0].name()), ("env", "memory"));
        let wasmi::ExternType::Memory(memory) = imports[0].ty() else {
            panic!("expected memory");
        };
        assert_eq!((memory.minimum(), memory.maximum()), (4, Some(32)));
        assert!(invoke(module, b"100*7", 1).unwrap_err().contains("fuel"));
        assert_eq!(calculate("100*7").unwrap(), "700");
        assert!(calculate(&"÷".repeat(129)).unwrap_err().contains("256"));
        // A maximal-length valid expression must fit the normal memory and fuel limits.
        assert_eq!(calculate(&format!("1{}", "+1".repeat(127))).unwrap(), "128");
    }
}
