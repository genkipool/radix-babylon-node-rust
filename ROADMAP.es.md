# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien quiera saber qué está hecho y qué viene después.

Estado a 2026-12-26. Leyenda: ✅ hecho · 🔄 en curso · ⏳ sin empezar.

## Fases

El trabajo tiene dos bloques. El **Bloque A** quita la necesidad del Gateway de Radix: `radixd`
ejecuta el nodo Java de Babylon (el oficial o el pequeño fork de este proyecto) como proceso hijo y
añade el indexador, una API compatible con la del Gateway, la exportación del historial y el acceso
P2P. El **Bloque B** sustituye después el nodo Java, pieza a pieza, por Rust dentro del mismo
binario, sin cambiar la CLI, la configuración ni los datos del operador. Las dos descargas (con Java
y 100 % Rust) seguirán disponibles.

### Bloque A: sin Gateway

| Fase | Qué entrega | Estado |
|---|---|---|
| F0 | Mediciones de partida de nodos reales, grabaciones de respuestas del Gateway, andamiaje | ✅ |
| [F1](docs/phases/F1.es.md) | `radixd` como binario único que instala, configura y supervisa un nodo Java más ligero, con la memoria controlada | ✅ |
| [F2](docs/phases/F2.es.md) | Ingesta y el índice: leer y verificar el *stream* del ledger, derivar saldos, bóvedas y NFT, sembrar el índice desde el estado de un nodo | ✅ |
| [F3](docs/phases/F3.es.md) | API compatible con el Gateway (las apps funcionan cambiando solo la URL), envío de transacciones, modo público con límites por cliente | 🔄 |
| F4 | Exportación del historial a Parquet con índices, subida automática al almacenamiento que elija cada operador y una API sobre ella | ⏳ |
| F5 | iroh: acceso sin certificados ni puertos abiertos, distribución P2P de segmentos del historial, relés propios, aprobación de las acciones peligrosas del nodo en la Radix Wallet del operador | ⏳ |
| F6 | Clientes (billeteras, conector, dApp toolkit, web `radix-community`) que ya no necesitan una URL central | ⏳ |
| F7 | Lecturas nativas en el nodo, indexador opcional y retirada del Gateway | ⏳ |

### Bloque B: el nodo en Rust

| Fase | Qué entrega | Estado |
|---|---|---|
| F8 | Base de pruebas sans-IO, grabación y comparación en sombra con el nodo Java | ⏳ |
| F9 | Piezas sin red en Rust (vertex store, safety rules, retransmisión de la mempool, configuración) llamadas desde Java | ⏳ |
| F10 | Sincronización del ledger en Rust | ⏳ |
| F11 | Red P2P en Rust, compatible byte a byte con los nodos Java | ⏳ |
| F12 | Consenso en Rust: primero en sombra, después siguiendo mainnet, después votando | ⏳ |
| F13 | Sin JVM en la variante Rust; nodo completo dentro de 4 GB de memoria | ⏳ |
| F14 | Transporte iroh/QUIC entre nodos Rust (añadido; el TCP se mantiene siempre) | ⏳ |

Qué se construyó en cada fase, cómo se probó y sus límites están en su página, enlazada en la tabla.
Qué cambia al actualizar `radixd`: [registro de cambios](CHANGELOG.es.md).
