# Sondas de la auditoría de VODKA

Usa un checkout temporal de la revisión 0f331e0875b1fec4acfb663a098a4d4bd7bc0fdc del repositorio skuza-oss/VODKA. Las tres sondas se añadieron para observar el comportamiento del código auditado, con datos sintéticos.

- Copia hle.rs a crates/larp-hle/tests/sxng_audit_hypothesis.rs.
- Copia pipeline.rs a crates/larp-pipeline/tests/sxng_audit_hypothesis.rs.
- Anexa loader_module.rs al final de crates/larp-loader/src/windows.rs en el checkout temporal.

Desde ese checkout ejecuta, con Rust 1.98.1 y Windows x64:

```powershell
cargo test --locked -p larp-loader --lib sxng_audit_hypothesis -- --nocapture
cargo test --locked -p larp-pipeline -p larp-hle --test sxng_audit_hypothesis -- --nocapture
```

Las sondas escriben directorios de ejecución en el temporal del usuario con prefijos sxng-audit-loader- y sxng-audit-pipeline-. Elimina solo los directorios de esa ejecución tras anotar los resultados. Retira también el checkout temporal al concluir.
