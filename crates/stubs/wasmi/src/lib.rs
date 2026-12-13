//! Inert stand-in for `wasmi` 1.1.0, wired through `[patch.crates-io]` in the root `Cargo.toml`
//! to keep the WebAssembly interpreter and `wasmparser` out of `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `typst-library` 0.15.1, `src/foundations/plugin.rs`, which loads and runs
//!   Typst `#plugin(...)` WebAssembly modules. It is the only dependent in `Cargo.lock`.
//! - Why inert in Quire: the core never emits `#plugin`, and `Module::new` always returns an error
//!   so no plugin instance is ever created.
//! - Removal condition: delete this crate and its patch entry when Typst exposes a feature flag
//!   that drops WebAssembly plugins. If Typst moves to another `wasmi` version, the `Cargo.lock`
//!   ratchet below fails: set the version in `Cargo.toml` to match and re-check the call site.
#![forbid(unsafe_code)]

use std::fmt::{self, Display, Formatter};
use std::marker::PhantomData;

/// Error returned whenever WebAssembly module loading or execution is attempted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(&'static str);

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Error {}

/// Inert engine configuration.
#[derive(Debug, Default, Clone)]
pub struct Config;

impl Config {
    pub fn wasm_relaxed_simd(&mut self, _enable: bool) -> &mut Self {
        self
    }
}

/// Inert WebAssembly execution engine.
#[derive(Debug, Default, Clone)]
pub struct Engine;

impl Engine {
    pub fn new(_config: &Config) -> Self {
        Self
    }
}

/// WebAssembly value types inspected by `typst-library`.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ValType {
    I32,
}

/// WebAssembly runtime values passed to and from plugin functions.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Val {
    I32(i32),
}

/// Inert function signature descriptor.
#[derive(Debug, Copy, Clone, Default)]
pub struct FuncType;

impl FuncType {
    pub fn params(&self) -> &[ValType] {
        &[]
    }

    pub fn results(&self) -> &[ValType] {
        &[]
    }
}

/// Inert linear memory type descriptor.
#[derive(Debug, Copy, Clone, Default)]
pub struct MemoryType;

/// Export type classification.
#[derive(Debug, Copy, Clone)]
pub enum ExternType {
    Func(FuncType),
    Memory(MemoryType),
}

/// Module export descriptor.
#[derive(Debug, Copy, Clone)]
pub struct ExportType;

impl ExportType {
    pub fn name(&self) -> &str {
        ""
    }

    pub fn ty(&self) -> ExternType {
        ExternType::Memory(MemoryType)
    }
}

/// Inert compiled WebAssembly module.
#[derive(Debug, Clone)]
pub struct Module;

impl Module {
    pub fn new(_engine: &Engine, _bytes: &[u8]) -> Result<Self, Error> {
        Err(Error("WebAssembly plugins are not supported"))
    }

    pub fn get_export(&self, _name: &str) -> Option<ExternType> {
        None
    }

    pub fn exports(&self) -> std::iter::Empty<ExportType> {
        std::iter::empty()
    }
}

/// Inert host-function linker.
#[derive(Debug, Clone)]
pub struct Linker<T> {
    engine: Engine,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Linker<T> {
    pub fn new(engine: &Engine) -> Self {
        Self {
            engine: engine.clone(),
            _marker: PhantomData,
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn func_wrap<F>(
        &mut self,
        _module: &str,
        _name: &str,
        _func: F,
    ) -> Result<&mut Self, Error> {
        Ok(self)
    }

    pub fn instantiate_and_start(
        &self,
        _store: &mut Store<T>,
        _module: &Module,
    ) -> Result<Instance, Error> {
        Err(Error("WebAssembly plugins are not supported"))
    }
}

/// Inert execution store holding host call data.
#[derive(Debug)]
pub struct Store<T> {
    data: T,
}

impl<T> Store<T> {
    pub fn new(_engine: &Engine, data: T) -> Self {
        Self { data }
    }

    pub fn data_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

/// Inert host-callback context.
#[derive(Debug)]
pub struct Caller<T> {
    data: T,
}

impl<T> Caller<T> {
    pub fn get_export(&self, _name: &str) -> Option<Extern> {
        None
    }

    pub fn data_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

/// Inert WebAssembly instance.
#[derive(Debug, Copy, Clone)]
pub struct Instance;

impl Instance {
    pub fn get_export<S>(&self, _store: &S, _name: &str) -> Option<Extern> {
        None
    }
}

/// Inert exported item handle.
#[derive(Debug, Copy, Clone)]
pub enum Extern {
    Func(Func),
    Memory(Memory),
}

impl Extern {
    pub fn into_func(self) -> Option<Func> {
        match self {
            Self::Func(func) => Some(func),
            Self::Memory(_) => None,
        }
    }

    pub fn into_memory(self) -> Option<Memory> {
        match self {
            Self::Memory(memory) => Some(memory),
            Self::Func(_) => None,
        }
    }
}

/// Inert exported function handle.
#[derive(Debug, Copy, Clone)]
pub struct Func;

impl Func {
    pub fn ty<S>(&self, _store: &S) -> FuncType {
        FuncType
    }

    pub fn call<S>(
        &self,
        _store: &mut S,
        _params: &[Val],
        _results: &mut [Val],
    ) -> Result<(), Error> {
        Err(Error("WebAssembly plugins are not supported"))
    }
}

/// Inert linear memory handle.
#[derive(Debug, Copy, Clone)]
pub struct Memory;

impl Memory {
    pub fn size<S>(&self, _store: &S) -> u64 {
        0
    }

    pub fn data<S>(&self, _store: &S) -> &[u8] {
        &[]
    }

    pub fn data_mut<S>(&self, _store: &mut S) -> &mut [u8] {
        &mut []
    }

    pub fn grow<S>(&self, _store: &mut S, _delta: u64) -> Result<u64, Error> {
        Err(Error("WebAssembly plugins are not supported"))
    }

    pub fn read<S>(&self, _store: &S, _offset: usize, _buffer: &mut [u8]) -> Result<(), Error> {
        Err(Error("WebAssembly plugins are not supported"))
    }

    pub fn write<S>(&self, _store: &mut S, _offset: usize, _buffer: &[u8]) -> Result<(), Error> {
        Err(Error("WebAssembly plugins are not supported"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_new_rejects_wasm_bytes() {
        let mut config = Config;
        config.wasm_relaxed_simd(false);
        let engine = Engine::new(&config);
        let err = Module::new(&engine, b"\0asm\x01\0\0\0").expect_err("stub must refuse modules");
        assert!(err.to_string().contains("not supported"));
    }

    #[test]
    fn cargo_lock_resolves_wasmi_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"wasmi\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no wasmi entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves wasmi from a registry, so the [patch.crates-io] stub in \
                 crates/stubs/wasmi no longer applies (Cargo only warns). Set the stub version to \
                 the one typst-library now requires and re-check its call site, or delete the stub \
                 and its patch entry if Typst can now drop wasmi by feature flag:\n{entry}"
            );
        }
    }
}
