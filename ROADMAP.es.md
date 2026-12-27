# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien quiera saber qué funciona hoy, qué viene después y cómo se sabe que está terminado.

Estado a 2026-12-27. Las fases van en este orden; no hay fechas. Todavía no se ha publicado ninguna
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

| Fase | Qué entrega | Estado |
|---|---|---|
| F0 | Mediciones con las que comparar | ✅ hecha |
| [F1](docs/phases/F1.es.md) | Un programa que lleva el nodo | ✅ hecha |
| [F2](docs/phases/F2.es.md) | El índice | ✅ hecha |
| [F3](docs/phases/F3.es.md) | API compatible con el Gateway | 🔄 últimas pruebas |
| [F4](#f4-toda-la-historia-en-ficheros) | Toda la historia, en ficheros | 🔄 en curso |
| [F5](#f5-nodos-accesibles-sin-puertos-abiertos) | Nodos accesibles sin puertos abiertos | ⏳ sin empezar |
| [F6](#f6-billeteras-y-apps-sin-una-dirección-central) | Billeteras y apps sin una dirección central | ⏳ sin empezar |
| [F7](#f7-el-gateway-apagado) | El Gateway, apagado | ⏳ sin empezar |
| [F8](#f8-cómo-comparar-los-dos-nodos) | Cómo comparar los dos nodos | ⏳ sin empezar |
| [F9](#f9-primeras-piezas-en-rust) | Primeras piezas en Rust | ⏳ sin empezar |
| [F10](#f10-sincronización-del-ledger-en-rust) | Sincronización del ledger en Rust | ⏳ sin empezar |
| [F11](#f11-la-red-en-rust) | La red en Rust | ⏳ sin empezar |
| [F12](#f12-el-consenso-en-rust) | El consenso en Rust | ⏳ sin empezar |
| [F13](#f13-un-nodo-sin-java) | Un nodo sin Java | ⏳ sin empezar |
| [F14](#f14-un-segundo-transporte-entre-nodos) | Un segundo transporte entre nodos | ⏳ sin empezar |

Qué se construyó de F1 a F3, cómo se probó y sus límites están en sus páginas. Qué cambia al
actualizar `radixd`, en el [registro de cambios](CHANGELOG.es.md).

## Bloque A: sin Gateway

### F3: lo que falta

Una billetera y una dApp reales con `radixd` en mainnet. En Stokenet está hecho. El resto, en
[su página](docs/phases/F3.es.md#6-lo-que-falta-de-f3).

### F4: toda la historia en ficheros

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

### F8: cómo comparar los dos nodos

Un simulador que repite siempre los mismos fallos, mensajes grabados de nodos Java reales y una forma
de que Rust funcione junto a Java sin actuar. **Terminada cuando** los mismos escenarios se ejecutan
contra los dos.

### F9: primeras piezas en Rust

Las partes que no tocan la red, llamadas desde Java: el almacén de bloques propuestos, las reglas que
impiden a un validador votar dos veces, el reenvío de transacciones pendientes y la configuración.
**Terminada cuando** cada una da lo mismo que su versión en Java. Si las reglas de voto fallan alguna
vez una comprobación, el nodo deja de votar.

### F10: sincronización del ledger en Rust

**Terminada cuando** un nodo sincroniza Stokenet desde cero y desde un snapshot, con su velocidad
comparada con la de Java.

### F11: la red en Rust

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

### F14: un segundo transporte entre nodos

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
