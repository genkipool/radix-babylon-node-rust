# Abrir la API a otras máquinas

[English](open-the-api.md) · [Índice de la documentación](../README.es.md)

`radixd` contesta su API compatible con el Gateway solo en la máquina donde corre. Esta guía la abre a
billeteras, dApps y páginas web de fuera. Hace falta un nodo completo con el índice lleno
([instalar un nodo](install.es.md)); todas las claves que se nombran aquí están en la
[referencia de configuración](configuration.es.md#public-la-api-para-otras-máquinas).

## 1. Elegir quién tiene el certificado

Las billeteras y las páginas web necesitan HTTPS, así que tu nodo necesita un nombre
(`api.example.org` aquí) que lleve hasta él y un certificado para ese nombre.

| Forma | Cuándo |
|---|---|
| Lo tiene `radixd` | Nada más sirve páginas web en la máquina. |
| Lo tiene un proxy inverso | Ya tienes uno (nginx, Caddy, HAProxy), o quieres HTTP/2: `radixd` solo habla HTTP/1.1. |

En los dos casos, los ajustes del paso 2 van en `/etc/radixd/radixd.toml`, con `public_http` al
principio del fichero, por encima de la primera `[sección]`. Si el nodo completo es el
[segundo de la máquina](install.es.md#un-segundo-nodo-en-la-misma-máquina), su fichero es
`/etc/radixd/full.toml`: usa ese aquí y en el paso 3, también detrás de `doctor`, y `radixd-full` en
`journalctl`.

## 2a. Con el certificado en `radixd`

certbot guarda sus ficheros donde solo los lee root. Haz que los entregue cada vez que consiga o renueve
el certificado. Guarda esto como `/usr/local/sbin/radixd-certificate`, ejecutable, con el usuario
con el que corre el servicio en lugar de `radixd` si es otro (`User=` en lo que muestra
`systemctl cat radixd`; `init` crea `radixd`), y pide el certificado una vez (certbot necesita
el puerto 80):

```sh
#!/bin/sh
# Deja cada certificado nuevo donde lo lee radixd.
set -e
install -d -o radixd -m 700 /etc/ssl/radixd
cd "$RENEWED_LINEAGE"
install -o radixd -m 600 fullchain.pem privkey.pem /etc/ssl/radixd/
```

```sh
sudo certbot certonly --standalone -d api.example.org \
  --deploy-hook /usr/local/sbin/radixd-certificate
```

Después escribe esto en el fichero de configuración:

```toml
public_http = true

[public]
certificate = "/etc/ssl/radixd/fullchain.pem"
private_key = "/etc/ssl/radixd/privkey.pem"
```

El certificado renovado se usa sin reiniciar.

## 2b. Detrás de un proxy inverso

Da a `radixd` una dirección a la que solo llegue el proxy. Con el proxy en esta misma máquina, escribe
esto en el fichero de configuración:

```toml
public_http = true

[public]
bind = "127.0.0.1:5209"
```

Apunta el proxy a esa dirección y haz que añada la dirección de cada cliente a `X-Forwarded-For`. A un
proxy de esta máquina se le cree sin ponerlo en la lista. Si está en otra, pon en `bind` una dirección
a la que llegue esa máquina y el proxy en `trusted_proxies`; si el proxy no está en esa lista, todos sus
clientes comparten los límites de uno solo.

## 3. Aplicarlo y comprobarlo

```sh
sudo radix-cli config check /etc/radixd/radixd.toml
sudo radix-cli systemd restart
sudo radix-cli doctor
```

`doctor` comprueba el certificado, y avisa cuando no hay ni certificado ni proxy: en ese caso,
cualquiera por el camino puede leer y cambiar las respuestas. Si el certificado lo tiene `radixd`,
abre el puerto 5209 en tu cortafuegos y en tu router. Después pregunta desde otra máquina (detrás de un proxy,
en el puerto del proxy: sin `:5209` si es el 443):

```sh
curl -X POST -H 'content-type: application/json' -d '{}' \
  https://api.example.org:5209/status/gateway-status
```

Si no contesta nadie, mira `journalctl -u radixd`: si dice que la API está abierta, lo que falla está
fuera de `radixd` (el nombre, el cortafuegos, el router o el proxy).

## 4. Qué tiene cada cliente

Cada cliente tiene una parte del trabajo del nodo, para que ninguno se lo lleve todo. Quien gasta la
suya recibe `429` y, en `Retry-After`, los segundos que debe esperar. Las partes se cambian con
`public.client_work_ms` y `public.client_saved_ms`. Los programas de esta máquina siguen usando
`127.0.0.1:5208`, sin esos límites.

## Volver a cerrarla

Pon `public_http = false` y reinicia: `sudo radix-cli systemd restart`.
