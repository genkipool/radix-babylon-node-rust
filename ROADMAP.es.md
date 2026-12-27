# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien quiera saber qué funciona hoy, qué viene después y cómo se sabe que está terminado.

Estado a 2026-12-28. Las fases van en este orden; no hay fechas. Todavía no se ha publicado ninguna
versión, y lo previsto puede cambiar al medirlo.

## Adónde va

Hoy una billetera, una dApp o un explorador necesita el Babylon Gateway: un servicio aparte, con una
base de datos PostgreSQL, en una dirección de la que dependen todos. Este proyecto pone dentro del
nodo lo que necesitan, en dos bloques:

- **Bloque A: sin Gateway.** `radixd` ejecuta el nodo Java de Babylon (el oficial o el pequeño fork
  de este proyecto) como proceso hijo. Añade el índice, una API compatible con el Gateway, la
  historia en ficheros y el acceso entre pares.
- **Bloque B: sin Java.** El nodo Java se sustituye pieza a pieza por Rust, dentro del mismo binario.
  Las órdenes, la configuración y los datos del operador siguen igual.

Las dos descargas, con Java y enteramente en Rust, seguirán disponibles.

## Qué funciona hoy

- Instalar, actualizar, vigilar y comprobar un nodo con un solo programa
  ([F1](docs/phases/F1.es.md)).
- Un índice del ledger, comprobado con los hashes del propio ledger ([F2](docs/phases/F2.es.md)).
- Las 36 rutas del Gateway, de lectura y de envío: una app cambia solo su URL
  ([F3](docs/phases/F3.es.md)).
- Abrir esa API a otras máquinas, con un reparto del trabajo entre clientes
  ([guía](docs/guides/open-the-api.es.md)).
- Un servidor MCP, para que un agente de IA cuide del nodo.

Es experimental y no se ha auditado: todavía no es para validadores.

## Las fases de un vistazo

✅ hecha · 🔄 en curso · ⏳ sin empezar

| Fase | Bloque | Qué es |
|---|---|---|
| ✅&nbsp;F0 | A | **Mediciones de partida.** Cuánto gasta el nodo Java y qué contesta el Gateway, grabado para comparar después. |
| ✅&nbsp;[F1](docs/phases/F1.es.md) | A | **Un programa que lleva el nodo.** `radixd` instala, configura, vigila y actualiza el nodo Java. |
| ✅&nbsp;[F2](docs/phases/F2.es.md) | A | **Un índice para buscar en el ledger.** Una base de datos dentro de `radixd` con los saldos, los NFT, los metadatos y los totales de cada token. |
| 🔄&nbsp;[F3](docs/phases/F3.es.md) | A | **Una API como la del Gateway.** Billeteras, dApps y exploradores leen saldos y envían transacciones a través de `radixd`. |
| 🔄&nbsp;[F4](#f4-toda-la-historia-en-ficheros) | A | **Toda la historia, en ficheros.** Las transacciones antiguas se guardan fuera del nodo, en ficheros que cualquiera puede comprobar y consultar. |
| ⏳&nbsp;[F5](#f5-nodos-accesibles-sin-puertos-abiertos) | A | **Nodos accesibles sin puertos abiertos.** Una billetera o una app llega a un nodo aunque esté detrás de un router doméstico. |
| ⏳&nbsp;[F6](#f6-billeteras-y-apps-sin-una-dirección-central) | A | **Billeteras y apps sin una dirección central.** Los programas que usa la gente aprenden a trabajar con varios nodos. |
| ⏳&nbsp;[F7](#f7-el-gateway-apagado) | A | **El Gateway, apagado.** Todo funciona 30 días sin él, y el nodo gasta menos memoria y disco. |
| ⏳&nbsp;[F8](#f8-un-banco-de-pruebas-para-comparar) | B | **Un banco de pruebas para comparar.** Los mismos escenarios y los mismos fallos, contra el nodo Java y contra el código en Rust. |
| ⏳&nbsp;[F9](#f9-las-primeras-piezas-en-rust) | B | **Las primeras piezas en Rust.** Las que no hablan con otros nodos, como las reglas que impiden a un validador votar dos veces. |
| ⏳&nbsp;[F10](#f10-sincronizar-el-ledger-con-rust) | B | **Sincronizar el ledger con Rust.** Pedir a otros nodos las transacciones que faltan, hasta estar al día. |
| ⏳&nbsp;[F11](#f11-hablar-con-otros-nodos-desde-rust) | B | **Hablar con otros nodos desde Rust.** Las conexiones y los mensajes de la red de Radix, iguales byte a byte. |
| ⏳&nbsp;[F12](#f12-el-consenso-en-rust) | B | **El consenso en Rust.** El acuerdo entre validadores, por votos, sobre qué transacciones se confirman y en qué orden. |
| ⏳&nbsp;[F13](#f13-un-nodo-sin-java) | B | **Un nodo sin Java.** Todo lo anterior junto, en un solo programa en Rust. |
| ⏳&nbsp;[F14](#f14-otra-forma-de-conectar-los-nodos) | B | **Otra forma de conectar los nodos.** Los nodos Rust podrán hablar entre sí también por iroh, la conexión de F5. |

Qué se construyó de F1 a F3, cómo se probó y sus límites están en sus páginas. Qué cambia al
actualizar `radixd`, en el [registro de cambios](CHANGELOG.es.md).

## Bloque A: sin Gateway

Fases F0 a F7. Al acabarlas, ninguna billetera ni app necesita el Gateway.

| Fase | Qué se hace |
|---|---|
| **F0**<br>Mediciones de partida | Se mide cuánta memoria, disco y tiempo usa el nodo Java, y se graban peticiones reales al Gateway con sus respuestas, en mainnet y en Stokenet.<br>**Antes:** nadie puede demostrar si un cambio mejora o empeora.<br>**Después:** cada cambio se compara con cifras y respuestas reales. |
| **[F1](docs/phases/F1.es.md)**<br>Un programa que lleva el nodo | Se crea `radixd`: un programa y un fichero de configuración. Descarga y comprueba el nodo Java, lo configura, lo arranca, vigila su salud y lo reinicia si falla. También lo actualiza, crea y comprueba copias del ledger (*snapshots*) y se hace cargo de un nodo que ya existe sin perder sus claves ni sus datos.<br>**Antes:** el nodo Java se instala, se vigila y se actualiza con herramientas aparte.<br>**Después:** lo hace un solo programa, que vuelve a la versión anterior si una actualización falla. |
| **[F2](docs/phases/F2.es.md)**<br>Un índice para buscar en el ledger | `radixd` lee del nodo cada transacción confirmada, la comprueba y apunta lo que cambia en una base de datos propia, el índice: saldos, NFT, metadatos y cuánto hay de cada token. Un nodo que ya funciona llena el índice con su estado actual, sin repetir toda la historia.<br>**Antes:** saber todo lo que tiene una cuenta exige el Gateway y su PostgreSQL.<br>**Después:** lo sabe `radixd`, en la misma máquina que el nodo. |
| **[F3](docs/phases/F3.es.md)**<br>Una API como la del Gateway | `radixd` contesta a las 36 rutas del Gateway con el mismo formato: leer cuentas y tokens, simular una transacción, enviarla y seguirla hasta que se confirma. Se compara con las respuestas grabadas en F0. El operador puede abrir esta API a otras máquinas, con límites para que un cliente no deje sin servicio a los demás.<br>**Antes:** el índice existe, pero las apps no saben preguntarle.<br>**Después:** una app lo usa cambiando solo la URL. |
| **[F4](#f4-toda-la-historia-en-ficheros)**<br>Toda la historia, en ficheros | Se copia toda la historia del ledger a ficheros que llevan las firmas de los validadores, y a tablas en las que se puede buscar. Los ficheros se suben solos a donde elija el operador, y `radixd` contesta con ellos lo que el nodo ya ha borrado. También llegan un menú en la terminal, abrir o cerrar la API en un paso y la documentación de la API.<br>**Antes:** la historia que un nodo borra para ahorrar disco, ya no la puede dar.<br>**Después:** la da a partir de los ficheros, y ahorra el disco. |
| **[F5](#f5-nodos-accesibles-sin-puertos-abiertos)**<br>Nodos accesibles sin puertos abiertos | Billeteras y apps se conectan al nodo con iroh, una conexión cifrada que atraviesa los routers domésticos. Se construye la forma de encontrar nodos y de cambiar a otro cuando uno falla, y los nodos se reparten la historia. El operador aprueba las acciones peligrosas desde su billetera, y un validador puede tener un segundo servidor que toma el relevo.<br>**Antes:** para usar un nodo desde fuera hay que abrir puertos y tener un dominio y un certificado.<br>**Después:** no hace falta nada de eso, y se encuentra otro nodo cuando uno falla. |
| **[F6](#f6-billeteras-y-apps-sin-una-dirección-central)**<br>Billeteras y apps sin una dirección central | Se cambian los programas que usa la gente para que trabajen con varios nodos: las billeteras de Android e iOS, el conector del navegador, las herramientas para hacer dApps y la web `radix-community`. Los cambios se ofrecen a quienes mantienen cada programa.<br>**Antes:** todos dependen de la dirección del Gateway: si falla, dejan de funcionar.<br>**Después:** cada uno tiene una lista de nodos y cambia de uno a otro solo. |
| **[F7](#f7-el-gateway-apagado)**<br>El Gateway, apagado | El nodo aprende a contestar por sí mismo lo esencial, así que el índice pasa a ser opcional. Los validadores dejan de gastar en datos que solo necesita una API, y el disco tiene un límite: la historia se borra solo cuando ya está exportada. Al final, todo se prueba 30 días sin Gateway.<br>**Antes:** el Gateway sigue encendido, por si algo aún lo necesita.<br>**Después:** no hace falta para nada. |

### F3: lo que falta

Una billetera y una dApp reales con `radixd` en mainnet. En Stokenet está hecho. El resto, en
[su página](docs/phases/F3.es.md#6-lo-que-falta-de-f3).

### F4: toda la historia, en ficheros

Un nodo puede borrar historia antigua para ahorrar disco. Con esta fase, esa historia se guarda antes
en ficheros que cualquiera puede comprobar y consultar, donde elija cada operador.

- **Exportación** del ledger en segmentos con las firmas de los validadores. Dos nodos escriben el
  mismo segmento, byte a byte.
- **Tablas Parquet** de transacciones, eventos, saldos, metadatos y validadores, con índices para
  buscar por cuenta o por recurso.
- **Las firmas de los validadores, comprobadas** antes de que nada entre en el índice: hoy solo se
  comprueba con los hashes del ledger.
- **Subida automática** a una carpeta, un servidor web, S3, archive.org o Hugging Face.
- **Respuestas antiguas sacadas de esos ficheros** cuando el nodo ya las ha borrado, como el tiempo
  activo de un validador.
- **Un menú en la terminal**, al ejecutar `radix-cli` a solas, una página de manual y más órdenes
  disponibles para los agentes de IA.
- **Público o privado en un paso**, sin reiniciar el nodo.
- **Documentación de la API** para quien haga una app.

**Terminada cuando** la historia de Stokenet y una parte de la de mainnet están publicadas en este
formato, una API contesta con ellas y la lista de validadores de una web real funciona con un nodo que
solo guarda historia reciente.

### F5: nodos accesibles sin puertos abiertos

Las conexiones usan [iroh](https://www.iroh.computer): cifradas, directas entre dos máquinas aunque
estén detrás de un router doméstico, y por un relé cuando no hay otro camino.

- **Leer un nodo desde cualquier sitio**, sin certificado, dominio ni puertos abiertos.
- **Encontrar nodos automáticamente**, y pasar a otro cuando uno falla.
- **Historia repartida entre nodos**, en vez de descargada de un servidor.
- **Relés de los propios operadores**, también para que la billetera conecte con las dApps.
- **Acciones peligrosas aprobadas en la Radix Wallet del operador**, también cuando las pide un
  agente de IA desde otro equipo.
- **Dos servidores para un validador:** el segundo toma el relevo solo, y nunca firman los dos a la
  vez.
- **Límites para la Core API del nodo** cuando se abre a la red local.
- **Esperar transacciones nuevas** en vez de preguntar una y otra vez, si al medirlo resulta mejor.

**Terminada cuando** una billetera y una app leen de un nodo detrás de un router sin nada abierto, una
billetera firma en una dApp solo con el relé de un operador, y las dos siguen al apagar ese nodo.

### F6: billeteras y apps sin una dirección central

Aquí el trabajo está en los programas que usa la gente: las billeteras de Android e iOS, el conector
del navegador, el dApp toolkit, la comprobación del inicio de sesión (ROLA), el SDK de Rust y la web
`radix-community`. La meta es que cada uno tenga una lista de nodos, encuentre otros y cambie de uno a otro solo.

La mayoría de estos programas no son de este proyecto: los cambios se ofrecerán a quienes los
mantienen. Si no los aceptan, habrá versiones aparte, marcadas como no oficiales.

**Terminada cuando** saldos, NFT, staking, historial, envíos e inicio de sesión funcionan en Stokenet y
en mainnet con el Gateway bloqueado, y siguen al apagar el nodo en uso.

### F7: el Gateway, apagado

- **El nodo contesta por sí mismo lo esencial**, así que el índice pasa a ser opcional.
- **Los validadores gastan menos** en datos que solo necesita una API.
- **Un disco con límite**, borrando historia solo después de exportarla.

**Terminada cuando** todo lo de F6 funciona 30 días sin una sola llamada al Gateway, y un nodo de mainnet
pasa siete días dentro de la memoria y el disco de [las metas](#metas-con-cifras).

## Bloque B: el nodo en Rust

Se busca gastar menos memoria y tener un solo programa que cuidar en vez de dos. El protocolo no
cambia.

Un fallo en el consenso puede parar un nodo o separarlo de la red. Por eso cada pieza se compara
primero con el nodo Java, y un nodo completo va siempre antes que un validador. Un nodo completo solo
sigue el ledger y no vota, así que puede funcionar pronto en mainnet; un validador vota primero en una
red privada, y solo después en Stokenet.

Fases F8 a F14:

| Fase | Qué se hace |
|---|---|
| **[F8](#f8-un-banco-de-pruebas-para-comparar)**<br>Un banco de pruebas para comparar | Se construye un simulador de red que repite siempre los mismos fallos, se graban mensajes de nodos Java reales y se prepara el nodo para que el código en Rust calcule al lado de Java sin actuar.<br>**Antes:** no se puede demostrar que el código en Rust hace lo mismo que Java.<br>**Después:** cada diferencia se ve antes de llegar a una red real. |
| **[F9](#f9-las-primeras-piezas-en-rust)**<br>Las primeras piezas en Rust | Se escriben en Rust cuatro partes del nodo que no hablan con otros nodos: dónde se guardan los bloques propuestos, las reglas que impiden votar dos veces, el reenvío de las transacciones pendientes y la configuración. El nodo Java las usa, y cada una se compara con la suya.<br>**Antes:** esas partes solo existen en Java.<br>**Después:** el nodo Java funciona con las de Rust, que dan el mismo resultado. |
| **[F10](#f10-sincronizar-el-ledger-con-rust)**<br>Sincronizar el ledger con Rust | Se escribe en Rust la parte que pide a otros nodos las transacciones que faltan y las comprueba, hasta que el nodo está al día. Se prueba con Stokenet entera y se compara la velocidad con la de Java.<br>**Antes:** Java pide las transacciones que faltan.<br>**Después:** lo hace Rust, desde cero o desde un snapshot. |
| **[F11](#f11-hablar-con-otros-nodos-desde-rust)**<br>Hablar con otros nodos desde Rust | Se escribe en Rust cómo encuentra un nodo a los demás, cómo abre con ellos una conexión cifrada y cómo escribe y lee sus mensajes, iguales byte a byte a los de Java. Se prueba con nodos Java reales y con mensajes mal formados.<br>**Antes:** solo Java sabe hablar con los demás nodos.<br>**Después:** Rust también, y los nodos Java no notan la diferencia. |
| **[F12](#f12-el-consenso-en-rust)**<br>El consenso en Rust | Se escribe en Rust el consenso: cómo los validadores acuerdan, por votos, qué transacciones se confirman y en qué orden. Primero solo calcula los votos y se comparan con los de Java durante semanas; después sigue mainnet sin votar; después vota en una red privada y en Stokenet.<br>**Antes:** solo Java calcula y firma los votos.<br>**Después:** Rust sigue mainnet sin votar, y vota en una red privada y en Stokenet. |
| **[F13](#f13-un-nodo-sin-java)**<br>Un nodo sin Java | Cuando ningún trabajo pasa ya por Java, se quita Java y queda un solo programa. Se ajusta la memoria y se prueba siete días seguidos en Stokenet y en mainnet. La descarga con Java sigue disponible.<br>**Antes:** hay dos programas en marcha, Java y Rust.<br>**Después:** hay uno, y un nodo completo con su índice cabe en 4 GB de memoria. |
| **[F14](#f14-otra-forma-de-conectar-los-nodos)**<br>Otra forma de conectar los nodos | Los nodos Rust podrán usar también entre ellos iroh, la conexión cifrada de F5. Si el otro nodo no la conoce, siguen con la TCP de hoy.<br>**Antes:** entre nodos solo hay conexiones TCP.<br>**Después:** hay dos caminos, y el TCP se mantiene siempre. |

### F8: un banco de pruebas para comparar

Un simulador que repite siempre los mismos fallos, mensajes grabados de nodos Java reales y una forma
de que Rust funcione junto a Java sin actuar. **Terminada cuando** los mismos escenarios se ejecutan
contra los dos.

### F9: las primeras piezas en Rust

Las partes que no tocan la red, llamadas desde Java: el almacén de bloques propuestos, las reglas que
impiden a un validador votar dos veces, el reenvío de transacciones pendientes y la configuración.
**Terminada cuando** cada una da lo mismo que su versión en Java. Si las reglas de voto fallan alguna
vez una comprobación, el nodo deja de votar.

### F10: sincronizar el ledger con Rust

**Terminada cuando** un nodo sincroniza Stokenet desde cero y desde un snapshot, con su velocidad
comparada con la de Java.

### F11: hablar con otros nodos desde Rust

Conexiones entre nodos iguales byte a byte a las de los nodos Java, que no notarán la diferencia.
**Terminada cuando** coincide con los mensajes grabados, habla con nodos Java reales y aguanta mensajes
mal formados.

### F12: el consenso en Rust

Primero calcula sus votos sin firmarlos y se comparan durante semanas con los de Java; después sigue
mainnet como nodo completo; después vota en una red privada con nodos de los dos tipos, y en Stokenet.
**Terminada cuando** el estado es el mismo en cada versión. No está previsto votar en mainnet.

### F13: un nodo sin Java

**Terminada cuando** ningún trabajo ha pasado a Java durante 30 días, y un nodo completo con su índice
pasa siete días en 4 GB de memoria, en Stokenet y en mainnet.

### F14: otra forma de conectar los nodos

Los nodos Rust podrán hablar entre sí también por iroh. La conexión TCP de hoy se mantiene siempre.

## Metas con cifras

| Meta | Hoy |
|---|---|
| **Memoria:** un nodo entero en 4 GB; con Java, el doble como mucho | Sin cumplir: solo el nodo Java pasa de 4 GB mientras los clientes leen muchas transacciones ([cifras](docs/guides/requirements.es.md#memoria)). |
| **Disco:** un nodo de 70 GB, o 140 GB como mucho | La cumple un nodo de mainnet podado a 30 días; con toda la historia, no ([cifras](docs/guides/requirements.es.md#disco)). |
| **Las mismas respuestas** que el Gateway | 5050 de 5073 peticiones grabadas en mainnet; las otras 23 están [explicadas una a una](docs/phases/F3.es.md#5-diferencias-con-el-gateway). |
| **El abuso** de unos clientes no deja fuera al resto | Cumplida en siete horas de ataques en mainnet ([cifras](docs/phases/F3.es.md#4-mediciones-antes-y-después)). |
| **Sin Gateway** en ninguna billetera ni app | F6 y F7. |
| **Sin Java** | F13. |

## Participar

Lo que más ayuda ahora es probar `radixd` en un nodo completo de Stokenet y contar qué falla:
[instalar](docs/guides/install.es.md) · [colaborar](CONTRIBUTING.es.md) ·
[seguridad](SECURITY.es.md).
