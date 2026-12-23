#![cfg(feature = "http")]
fn runtime_builder() -> rama_js::JsRuntimeBuilder {
    #[cfg(feature = "test-utils")]
    rama_js::test_utils::use_compilation_cache(env!("CARGO_TARGET_TMPDIR"));
    rama_js::JsRuntime::builder().with_backend(rama_js::JsBackend::Interpreter)
}

fn resolver_builder() -> rama_pac::PacResolverBuilder {
    rama_pac::PacResolver::builder().with_runtime(runtime_builder().without_loop_iteration_limit())
}

#[path = "../suites/layer.rs"]
mod suite;
