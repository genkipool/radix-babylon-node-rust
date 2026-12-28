# Qué máquina necesita un nodo

[English](requirements.md) · [Índice de la documentación](../README.es.md)

CPU, memoria, disco y red que usan el nodo Java y `radixd`, para quien elige un servidor. Cada cifra
se midió en un nodo real, salvo donde dice *estimado* o *sin probar*.

## Dos programas en una máquina

Hoy un nodo son dos programas, y en la máquina tienen que caber los dos:

- **El nodo Java** sigue la red y guarda el ledger. `radixd` lo arranca y lo vigila.
- **`radixd`**, en Rust, guarda el índice y responde la API compatible con el Gateway. En un validador
  va sin el índice.

Todavía no existe un nodo escrito entero en Rust: véase [la última sección](#el-nodo-entero-en-rust).

## Qué máquina elegir

| Uso | CPU | Memoria | Disco (SSD) |
|---|---:|---:|---:|
| Stokenet, validador (sin índice ni API) | 1 | 8 GB | 40 GB |
| Stokenet, nodo completo con la API | 2 | 8 GB | 40 GB |
| Mainnet, nodo completo con la API y toda la historia (*estimado*) | 4 | 8 GB | 500 GB |
| Mainnet, nodo completo con la API, podado a 30 días (*estimado*) | 4 | 8 GB | 80 GB |

Qué se ha probado:

- Stokenet, validador: siete días con 1 CPU y 7,7 GiB.
- Stokenet, nodo completo con la API: solo en parte. Una máquina virtual de 8 GB llenó el índice y
  atendió a una billetera.
- Mainnet, nodo completo con la API y toda la historia: *estimado*. Se midió en una máquina con 8
  CPU y 31 GiB.
- Mainnet, nodo completo con la API, podado a 30 días: *estimado*. Necesita un ledger ya podado: una
  primera sincronización guarda la historia hasta que se poda.

A tener en cuenta:

- La memoria es mayor que la que usan los programas, para dejar sitio al sistema y a su caché de
  ficheros.
- No se ha probado un disco mecánico.
- El objetivo del proyecto es que un nodo entero quepa en la memoria que fija la fase F13 de la
  [hoja de ruta](../../ROADMAP.es.md). Todavía no lo cumple: lo supera el validador de Stokenet
  medido más abajo, y también un nodo completo mientras los clientes leen
  muchas transacciones.

## Memoria

| Programa y momento | Medido | En |
|---|---:|---|
| Nodo Java, siguiendo mainnet | 3,0 GiB | nodo completo, 24 horas |
| Nodo Java, mainnet, mientras los clientes leen muchas transacciones | 4,0 GiB de media, 4,3 GiB de pico | nodo completo, [casi un día](../phases/F3.es.md#4-mediciones-antes-y-después) |
| Nodo Java, validador de Stokenet | unos 4,1 GiB de media, 4,4 GiB de pico | 7 días |
| `radixd` con el índice, siguiendo mainnet | 0,1–0,2 GiB | nodo completo |
| `radixd` con abusos en la dirección pública | 1,09 GiB de pico | nodo completo |
| `radixd` sin el índice | 6 MiB | laboratorio |
| Llenar el índice la primera vez, mainnet | 1,2 GiB más de pico, durante hora y cuarto | nodo completo, 8 CPU |
| Llenar el índice la primera vez, Stokenet | 1,3 GiB más de pico, durante unos 3 minutos | máquina virtual; el índice tiene más tablas desde entonces |

Así, un nodo de mainnet usa unos 3,2 GiB mientras sigue la red, y llegaría a unos 5,4 GiB si llenara
el índice mientras los clientes leen muchas transacciones, o si abusaran de su dirección pública (la
suma de los dos picos). El índice se llena una vez; solo
se vuelve a llenar si se pierde, si se queda por detrás de lo que guarda el nodo o tras una
actualización de `radixd` que cambie sus tablas.

Son las cifras de los ajustes que escribe `radix-cli init`: 2 GiB de memoria de Java (*heap*) y medio
GiB para la memoria directa y otro medio para la caché de la base de datos. Las dos primeras filas, las
de mainnet, se midieron con el doble de esa caché, así que pueden quedar algo altas. Con los ajustes oficiales, el nodo Java ocupó
9,2 GiB en la misma máquina.

Están redondeadas. Cómo se midieron casi todas:
[F1 §4](../phases/F1.es.md#4-mediciones-antes-y-después) para el nodo Java y
[F3 §4](../phases/F3.es.md#4-mediciones-antes-y-después) para `radixd` en mainnet. La fila sin el índice
y el llenado en Stokenet solo están aquí.

## Disco

| Qué | Mainnet | Stokenet |
|---|---:|---:|
| Ledger del nodo Java oficial, con sus propios índices | 819 GB | 35 GB |
| El mismo ledger, recomprimido con los ajustes del fork | 325 GB | 20 GB |
| El mismo, podado a 30 días | 16,4 GB | 8 GB |
| Índice de `radixd` | 2 a 3 GB | 1 GB |

- Medido en diciembre de 2026, en mainnet con unos 575 millones de versiones. El ledger crece unos
  85 millones de versiones al año: unos 50 GB al año con el tamaño de la segunda fila (*estimado*).
- La segunda y la tercera fila necesitan el [fork](../ARCHITECTURE.es.md#el-fork-del-nodo-java). El fork comprime
  los ficheros que escribe. Los que ya había escrito el nodo oficial se comprimen aparte: cómo
  [convertir un ledger existente](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/configuration.es.md#rocksdb)
  y cómo
  [podarlo](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/prune-history.es.md).
- La poda borra la historia para siempre. Está apagada si el operador no la enciende.
- Deja espacio libre: con el disco lleno, el nodo se para hasta que vuelve a haber sitio.

## CPU

- Siguiendo mainnet, el nodo Java usó entre 0,03 y 0,06 de un núcleo.
- La ruta más pesada de la API puede usar la mitad de los núcleos de la máquina, que es el límite que
  `radixd` pone por defecto a sus lecturas.
- Llenar el índice usa hasta 8 hilos. Con menos CPU tarda más; cuánto, en mainnet, está sin probar.

## Red

- Siguiendo mainnet: unos 40 KB/s de entrada y 31 KB/s de salida, medidos durante 90 segundos en un
  nodo al que no se había conectado ningún otro. Serían unos 190 GB al mes (*estimado*); con el puerto
  30000 accesible desde fuera pueden ser más (*sin probar*). Aparte van la primera sincronización y lo
  que responde la API.
- El puerto 30000 (TCP) abierto a la red, para los demás nodos. No hace falta abrir nada más, salvo que
  [abras la API](open-the-api.es.md).

## Sistema

Linux con systemd. `sudo radix-cli doctor` comprueba el reloj, la memoria, el puerto y los límites de
la máquina, y dice qué arreglar.

## El nodo entero en Rust

Las fases F8 a F13 de la [hoja de ruta](../../ROADMAP.es.md) sustituyen el nodo Java por Rust dentro
de `radixd`. **Todavía no se puede instalar y no hay nada medido.** Su objetivo es la memoria que fija
la hoja de ruta, y CPU, disco y red no peores que las cifras de arriba.
