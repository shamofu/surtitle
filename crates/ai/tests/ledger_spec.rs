use std::{collections::HashMap, fs, path::Path};

fn read_module(stem: &str) -> syn::File {
    let paths: Vec<_> = ["src", "src/ledger", "src/vertex/fault_tests"]
        .map(|dir| Path::new(dir).join(format!("{stem}.rs")))
        .into_iter()
        .filter(|path| path.is_file())
        .collect();
    let [path] = paths.as_slice() else {
        panic!("AiDispatchLedger.tla: expected one source file for {stem}.rs, found {paths:?}");
    };
    syn::parse_file(&fs::read_to_string(path).unwrap()).unwrap()
}

fn declares(module: &syn::File, name: &str) -> bool {
    module.items.iter().any(|item| match item {
        syn::Item::Fn(f) => f.sig.ident == name,
        syn::Item::Impl(block) => block
            .items
            .iter()
            .any(|item| matches!(item, syn::ImplItem::Fn(f) if f.sig.ident == name)),
        _ => false,
    })
}

#[test]
fn ledger_model_references_rust_functions() {
    let model =
        fs::read_to_string("../../.agents/skills/ai-dispatch-ledger/spec/AiDispatchLedger.tla")
            .unwrap();
    let mut modules = HashMap::new();
    for (index, line) in model.lines().enumerate() {
        for word in line.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.' | ':')) {
            let Some((stem, name)) = word.trim_matches('.').split_once(".rs:") else {
                continue;
            };
            let module = modules.entry(stem).or_insert_with(|| read_module(stem));
            assert!(
                declares(module, name),
                "AiDispatchLedger.tla:{}: replace {stem}.rs:{name} with a current function name",
                index + 1
            );
        }
    }
    assert!(
        !modules.is_empty(),
        "No Rust references in AiDispatchLedger.tla"
    );
}

#[test]
fn commented_and_quoted_functions_are_not_declarations() {
    let module = syn::parse_file(
        r##"
        /*
        fn removed() {}
        */
        const EXAMPLE: &str = r#"
        fn renamed() {}
        "#;
        "##,
    )
    .unwrap();
    assert!(!declares(&module, "removed"));
    assert!(!declares(&module, "renamed"));
}
