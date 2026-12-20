# Aura RGB

Aplicación nativa de Windows para configurar la iluminación del PC y la
pantalla USB del teclado AJAZZ AK820 Pro. Escrita en Rust con egui.

- Colores y efectos independientes por dispositivo.
- Sincronización de placa y RAM, secuencias y fundidos de colores.
- Efectos nativos del teclado y carga de imágenes o GIF en su pantalla.
- Restauración del perfil al iniciar Windows mediante el servicio AuraRam.

La compatibilidad actual se limita al controlador ASUS Aura USB
`0B05:1939`, dos módulos XPG con controlador ENE `AUDA0-E6K5-0101` y el
AJAZZ AK820 Pro por cable `0C45:8009`.

## Compilar en Windows

Se requiere PowerShell 7, Rust con la toolchain de Windows GNU y
[WinLibs](https://winlibs.com/) en el PATH. Para acceder a la RAM,
instala [PawnIO](https://pawnio.eu/).

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
.\preparar-modulo.ps1
cargo +stable-x86_64-pc-windows-gnu test --locked
cargo +stable-x86_64-pc-windows-gnu build --release --locked
.\instalar.ps1 -Comprobar
```

Desde PowerShell 7 como administrador, ejecuta `.\instalar.ps1` con la
misma cuenta que usará Aura. Consulta [SERVICIO.md](SERVICIO.md) para
configurar la iluminación, el inicio automático y la pantalla.

## Licencias y referencias

Aura RGB se distribuye bajo la [GNU GPL v2](LICENSE). Los controladores de
la placa ASUS y de la RAM ENE incluyen adaptaciones de los controladores de
[OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB), distribuido bajo GPL
v2. Los titulares originales mantienen sus derechos sobre su código.

El módulo firmado `SmbusPIIX4.bin` se descarga de
[PawnIO.Modules 0.2.12](https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12).
El módulo no se distribuye en este repositorio. Se incluye su
[licencia LGPL 2.1](assets/PawnIO.Modules-COPYING.txt).

El controlador del teclado se basa en la documentación de
[ak820-linux](https://github.com/hcristosm/ak820-linux),
[ajazzctl](https://github.com/SpawW/ajazzctl) y
[AJAZZ AK820 Pro Driver](https://github.com/igordev96/AJAZZ-AK820-Pro-Driver).
