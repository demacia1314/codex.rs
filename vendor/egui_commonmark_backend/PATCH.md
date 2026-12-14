# Local renderer hook

Source is [egui_commonmark_backend 0.22.0](https://github.com/lampsitter/egui_commonmark/tree/2de1e1eea07d1af541f0cd8dacc921881dc5804b/egui_commonmark_backend) from crates.io. Upstream licenses are included.

Only src/misc.rs changes behavior. Two stroke widths in src/elements.rs use explicit f32 suffixes for current Rust compilers. A cache may opt into a custom code block renderer after parsing and syntax highlighting. Keeping the parser intact preserves list nesting, block quotes, reference links and code fences in streaming responses. Other callers retain the upstream renderer. Remove this patch when egui_commonmark offers a code block hook.
