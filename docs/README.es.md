# Documentación

[English](README.md) · [README del proyecto](../README.es.md)

## Páginas

| Página | Qué responde |
|---|---|
| [Arquitectura](ARCHITECTURE.es.md) | Qué procesos corren, qué puertos escuchan y cómo una transacción del ledger se convierte en una respuesta de la API. |
| [Decisiones de arquitectura](adr/README.es.md) | Por qué se tomó cada elección que da forma al código, qué se descartó y qué cuesta. |
| [Modelo de amenazas](security/threat-model.es.md) | Cada entrada que acepta radixd, quién la controla y cómo se limita y se prueba, fase a fase. |
| [Cómo trabajar en este repositorio](../AGENTS.es.md) | Dónde va cada cosa, las reglas que comprueba cada puerta de QA y cómo cambiar algo (para personas y agentes de IA). |
| [Ramas](BRANCHES.es.md) | Una rama por fase, cómo se cierra una fase y cómo llega un arreglo a una fase cerrada. |
| [Presupuesto de CI](CI-BUDGET.es.md) | Qué flujos corren, cuándo y cuánto tardan (medido). |
| [Fase F1](phases/F1.es.md) · [Fase F2](phases/F2.es.md) | Qué construyó cada fase cerrada, cómo se probó y sus mediciones antes y después. |
| [Hoja de ruta](../ROADMAP.es.md) | Las fases, lo hecho y lo que viene. |

## Glosario

| Término | Qué significa aquí |
|---|---|
| Gateway | El Babylon Gateway oficial: un servicio aparte, con su propia base de datos, que responde a billeteras y dApps. radixd lo sustituye. |
| API compatible con el Gateway | La API de radixd que responde las rutas del Gateway con el mismo JSON, desde el índice propio de radixd. |
| nodo Java | El nodo Babylon oficial (`babylon-node`), que radixd ejecuta como proceso hijo durante el Bloque A. Este proyecto usa un fork con añadidos pequeños y documentados. |
| Core API | La API HTTP interna del nodo Java. radixd lee el ledger a través de ella. |
| stream N10a | La ruta del fork en la Core API `/core/stream/ledger-transactions`: el ledger en páginas de transacciones, recibos y pruebas, leído de las tablas del propio nodo. |
| índice | La base RocksDB de radixd con las filas que necesita la API, construida con páginas del ledger verificadas. |
| siembra | Llenar un índice vacío desde la base del propio nodo en su versión actual, en vez de reproducir el ledger desde la génesis. |
| versión de estado | La posición del ledger: sube en uno con cada transacción confirmada. |
| recibo | Lo que hizo una transacción confirmada: comisiones, cambios de saldo, entidades creadas y cambiadas. El nodo lo guarda en SBOR. |
| SBOR | La codificación binaria de Radix para los datos del ledger. |
| prueba (firmada) | Una prueba del ledger firmada por los validadores; radixd comprueba cada página con ellas. |
| época, ronda | Unidades de tiempo del consenso. Una época tiene muchas rondas; cada ronda confirma cero o más transacciones. |
| Bloque A, Bloque B | El Bloque A (fases F0–F7) elimina el Gateway; el Bloque B (F8–F13) sustituye el nodo Java por Rust dentro de radixd. |
| fase (F*N*) | Un paso de la hoja de ruta, desarrollado en su rama `fN` y cerrado con la etiqueta `fN-closed`. |
| loopback | `127.0.0.1`: solo se alcanza desde la misma máquina. |
