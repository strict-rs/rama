fn runtime_builder() -> rama_js::JsRuntimeBuilder {
    #[cfg(feature = "test-utils")]
    rama_js::test_utils::use_compilation_cache(env!("CARGO_TARGET_TMPDIR"));
    rama_js::JsRuntime::builder()
}

#[path = "suites/containment.rs"]
mod suite;
