# Texto para personas, en español. Cada mensaje existe también en los demás catálogos.
version = { $name } { $version }
usage =
    Uso: { $name } <orden>
      version                 muestra la versión
      config check <fichero>  comprueba radixd.toml sin aplicarlo
unknown-command = Orden desconocida: { $command }. Ejecuta «{ $name } help» para ver la lista.
config-read-failed = No se pudo leer { $path }: { $reason }
config-invalid = { $path } no se ha aceptado: { $reason }. No se ha cambiado nada; corrige el fichero y vuelve a comprobarlo.
config-ok = { $path } es válido.
config-origin-file = fichero
config-origin-env = variable de entorno
config-origin-default = valor por defecto
config-warnings = { $count ->
    [one] Hay una combinación que conviene revisar (el nodo arrancará igualmente):
   *[other] Hay { $count } combinaciones que conviene revisar (el nodo arrancará igualmente):
}
warning-validator-index = Validador con índices: más disco y memoria en la máquina que no debe perder propuestas. Las consultas las atienden los nodos completos.
warning-validator-serves-public = Validador sirviendo a otros: lecturas, vista previa y sincronización compiten con el consenso. Sírvelo desde un nodo completo.
warning-validator-public-http = Validador con el puerto HTTPS abierto: un puerto expuesto en la máquina que no debe perder propuestas.
warning-validator-archive = Validador con la opción Archivo: el historial completo va en un nodo completo.
warning-validator-relay = Validador con relé: el tráfico del relé compite con el consenso.
warning-validator-snapshots = Validador haciendo snapshots: trabajo de disco y red que compite con el consenso.
warning-serve-without-index = Sirviendo a otros sin índices: solo se ofrecen vista previa, protocolo ligero, suscripciones y sincronización.
warning-http-without-index = Puerto HTTPS abierto sin índices: las rutas compatibles con el Gateway no tienen qué leer.
warning-destinations-unused = Hay destinos de subida, pero la opción Archivo está desactivada, así que no se sube nada.
warning-archive-without-destination = Opción Archivo activada sin destino: el historial se queda solo en esta máquina.
