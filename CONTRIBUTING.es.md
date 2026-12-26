# Colaborar

[English](CONTRIBUTING.md) · [README](README.es.md) · [Arquitectura](docs/ARCHITECTURE.es.md)

Para quien quiera cambiar el código o las páginas. Una vulnerabilidad no se comunica aquí:
[política de seguridad](SECURITY.es.md).

Primero [compílalo](README.es.md#compilación-y-comprobaciones) y después activa las comprobaciones de cada commit
(necesitan `gitleaks`):

```sh
git config core.hooksPath .githooks
```

Antes de un *pull request*, ejecuta lo mismo que ejecutará la CI. Las herramientas que necesita se
instalan en [`qa.yml`](.github/workflows/qa.yml), salvo `jq` y Python 3, que las máquinas de GitHub ya
traen:

```sh
for part in lint tests coverage; do QA_GROUP=$part scripts/qa/all.sh || break; done
```

La cuarta parte, `local`, compara con datos del ledger que no están en el repositorio: no te hace falta.

Lo que rechazan las comprobaciones, entre otras cosas:

- una línea de código nueva por la que no pasa ninguna prueba;
- una página a la que en el otro idioma le falta un apartado, una fila de tabla o un bloque de código.
  Una frase cambiada en un solo idioma no la notan: cambia `X.md` y `X.es.md` a la vez;
- una frase para el operador escrita en el código: viven en `crates/i18n/locales`, en los dos idiomas;
- una clave de `radixd.toml` que falte en la [referencia de configuración](docs/guides/configuration.es.md);
- un fichero de código de más de 400 líneas.
