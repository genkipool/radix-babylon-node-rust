# Documentación

[English](README.md) · [README del proyecto](../README.es.md)

## Páginas

| Página | Qué responde | Para |
|---|---|---|
| [Arquitectura](ARCHITECTURE.es.md) | Qué procesos corren, qué puertos escuchan, cómo una transacción del ledger se convierte en una respuesta de la API y qué añade el fork del nodo Java. | operadores, revisores, colaboradores |
| [Qué máquina necesita un nodo](guides/requirements.es.md) | CPU, memoria, disco y red que usan el nodo Java y `radixd`, medidos, y qué servidor elegir. | operadores |
| [Instalar un nodo](guides/install.es.md) | Cómo poner a funcionar un nodo: desde cero, o a partir de uno que gestiona `babylon-nodecli`. | operadores |
| [Abrir la API a otras máquinas](guides/open-the-api.es.md) | Cómo dejar que billeteras, dApps y páginas web de fuera usen el nodo, con HTTPS. | operadores |
| [Referencia de configuración](guides/configuration.es.md) | Cada clave de `radixd.toml`, qué hace y su valor por defecto; qué claves aún no tienen efecto. | operadores |
| [Decisiones de arquitectura](adr/README.es.md) | Por qué se tomó cada elección que da forma al código, qué se descartó y qué cuesta. | revisores, colaboradores |
| [Modelo de amenazas](security/threat-model.es.md) | Cada entrada que acepta radixd, quién la controla y cómo se limita y se prueba, fase a fase. | revisores de seguridad, operadores |
| [Política de seguridad](../SECURITY.es.md) | Cómo informar de una vulnerabilidad y qué entra en su alcance. | revisores de seguridad |
| [Fase F0](phases/F0.es.md) · [Fase F1](phases/F1.es.md) · [Fase F2](phases/F2.es.md) · [Fase F3](phases/F3.es.md) | Qué construyó cada fase, cómo se probó y sus mediciones antes y después. | revisores, operadores |
| [Fallos oficiales](OFFICIAL-ISSUES.es.md) | Fallos encontrados en el Gateway y el nodo oficiales, y qué hace radixd en su lugar. | todos |
| [Hoja de ruta](../ROADMAP.es.md) | Las fases, lo hecho y lo que viene. | todos |
| [Registro de cambios](../CHANGELOG.es.md) | Qué cambia al actualizar radixd y qué tienes que hacer. | operadores |
| [Colaborar](../CONTRIBUTING.es.md) | Cómo comprobar un cambio antes de proponerlo. | colaboradores |

## Glosario

| Término | Qué significa aquí |
|---|---|
| Gateway | El Babylon Gateway oficial: un servicio aparte, con su propia base de datos, que responde a billeteras y dApps. radixd lo sustituye. |
| API compatible con el Gateway | La API de radixd que responde las rutas del Gateway con el mismo JSON, desde el índice propio de radixd y, para simulaciones, envíos y contenido de transacciones, desde el nodo. |
| nodo Java | El nodo Babylon oficial (`babylon-node`), que radixd ejecuta como proceso hijo durante el Bloque A. Este proyecto usa un fork con añadidos pequeños, listados en [El fork del nodo Java](ARCHITECTURE.es.md#el-fork-del-nodo-java). |
| Core API | La API HTTP interna del nodo Java. radixd lee el ledger a través de ella. |
| stream N10a | La ruta del fork en la Core API `/core/stream/ledger-transactions`: el ledger en páginas de transacciones, recibos y raíces del ledger, leído de las tablas del propio nodo. |
| índice | La base RocksDB de radixd con las filas que necesita la API, construida con páginas del ledger verificadas. |
| índices del nodo | Los índices opcionales del ledger del propio nodo Java (`init --indexes=on\|off`): el de ejecución y el de cuentas. No son el índice de radixd. |
| siembra | Llenar un índice vacío desde la base del propio nodo en su versión actual, en vez de reproducir el ledger desde la génesis. |
| versión de estado | La posición del ledger: sube en uno con cada transacción confirmada. |
| recibo | Lo que hizo una transacción confirmada: comisiones, cambios de saldo, entidades creadas y cambiadas. El nodo lo guarda en SBOR. |
| SBOR | La codificación binaria de Radix para los datos del ledger. |
| prueba (firmada) | Una prueba del ledger firmada por los validadores. radixd aún no las comprueba: comprueba que cada página reconstruye las raíces del ledger que declara. |
| época, ronda | Unidades de tiempo del consenso. Una época tiene muchas rondas; cada ronda confirma cero o más transacciones. |
| Bloque A, Bloque B | El Bloque A (fases F0–F7) elimina el Gateway; el Bloque B (F8–F14) sustituye el nodo Java por Rust dentro de radixd (F8–F13) y añade iroh/QUIC entre nodos Rust (F14). |
| fase (F*N*) | Un paso de la [hoja de ruta](../ROADMAP.es.md), de F0 a F14. |
| loopback | `127.0.0.1`: solo se alcanza desde la misma máquina. |
| cursor | El registro propio del índice con la última versión de estado que contiene, escrito en la misma escritura atómica que las filas. Sin cursor, el índice no se sigue. |
| *column family* | Una tabla con nombre dentro de una base RocksDB; la base del nodo y el índice tienen varias cada uno. |
| instancia secundaria | Una apertura de solo lectura de una base RocksDB que otro proceso está escribiendo, que se pone al día con su registro de escritura anticipada; la siembra lee así la base del nodo. |
| registro de auditoría | `/var/lib/radixd/admin-audit.jsonl`: una línea por acción de administración, escrita antes de que la acción se ejecute. |
| MCP | Model Context Protocol: la forma en que un agente de IA llama a herramientas. `radix-cli mcp` ofrece las lecturas y acciones del nodo a un agente que lanza el operador. |
| iroh | Una biblioteca de conexiones entre pares (QUIC, perforación de NAT, relés) prevista para acceder sin certificados ni puertos abiertos (F5, F14). |
| AppCDS | El uso compartido de datos de clases de Java: un archivo guardado de clases cargadas que hace que la JVM arranque antes (`[java] class_data_archive`). |
| Kestrel | El servidor web del Gateway oficial (ASP.NET Core); radixd copia sus temporizadores de conexión. |
| *DNS rebinding* | Un ataque en el que el nombre de una página web se apunta a 127.0.0.1 para que el navegador trate un servicio local como del mismo origen que la página. |
