# Política de seguridad

[English](SECURITY.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien encuentre una vulnerabilidad.

Informa de una vulnerabilidad en privado mediante "Report a vulnerability" de GitHub en este
repositorio, nunca en una issue pública. Incluye la versión (`radixd --version`), qué envía el
atacante y qué ocurre. Recibirás respuesta en un plazo máximo de 7 días.

## Alcance

Este software es experimental (fase F3, en desarrollo) y no está pensado para validadores. Dentro
del alcance: el binario `radixd`, su socket de administración, su servidor MCP, su API compatible
con el Gateway, su escucha de métricas, las unidades systemd que genera y los scripts de compilación
de lanzamientos. También dentro: lo que el fork añade al nodo Java (ramas `radixd-f*` de
genkipool/babylon-node, listadas en [El fork del nodo
Java](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java)). Fuera del alcance: el resto del nodo oficial
de Radix en Java y sus librerías.

El modelo de amenazas está en [`docs/security/threat-model.es.md`](docs/security/threat-model.es.md).
