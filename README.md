# Laboratorio SXNG

Rama independiente para fuentes y recetas reproducibles de prueba. El producto y la documentación principal se desarrollan en main. Usa un checkout separado y apunta SXNG_LAB_ROOT a esta carpeta si trabajas desde un worktree.

- automation/roadmap.test.mjs verifica la automatización con una API simulada. Desde el checkout de lab ejecuta node --test automation/roadmap.test.mjs. Define SXNG_ROOT cuando el checkout de producto no se llame SXNG o no sea una carpeta hermana.
- experiments/cache_concurrency.py reproduce la comparación sintética de caché. Ejecuta python -B experiments/cache_concurrency.py.
- kits/vodka-audit conserva las cuatro sondas Rust y la receta para la revisión auditada.
- kits/B01-loader se crea al implementar B01. Guarda ahí el invitado sintético y sus fuentes reproducibles.

Usa una carpeta nueva en runs para cada ejecución. Mantén fuera de Git los informes detallados, binarios, datos de títulos, capturas, perfiles privados y cachés. Retira las salidas temporales una vez anotado el resultado.
