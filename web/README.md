# Verum web

Build the browser bindings from the repository root, then install and build the client from this directory. On Windows hosts that require native CPU flags for release builds, restore the standard wasm32 features explicitly in the same PowerShell process:

```powershell
$env:RUSTFLAGS='-C target-cpu=x86-64-v3 -C target-feature=+bulk-memory,+multivalue,+mutable-globals,+nontrapping-fptoint,+reference-types,+sign-ext'
wasm-pack build crates/verum-wasm --target web --out-dir ../../web/src/wasm-pkg --profile wasm-release
Set-Location web
npm ci
npm test
npm run build
npm run preview
```

The production client opens at the root. The match worker owns the game; another worker owns the running search. Interrupting that worker immediately cancels a search without losing the game. The series and both colours' turns come from the same match contract. Token styles and the browser bindings are build outputs.
