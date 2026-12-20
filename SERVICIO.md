# Perfiles de iluminación de Aura

Windows inicia AuraRam automáticamente con la dependencia PawnIO. La opción
de abrir Aura en la bandeja es independiente del servicio. La interfaz y
el servicio comparten el archivo aura.cfg de la cuenta que instaló Aura.
Un perfil anterior con un único color se lee como el mismo efecto para
la placa, el teclado y la RAM.

En Iluminación, elige Placa, Teclado o RAM y configura cada dispositivo.
Activa Sincronizar placa y RAM para que la memoria siga el efecto, los colores y el reloj de la placa. Al desactivarlo recuperas los ajustes independientes de la RAM.

Para combinar colores por pasos, elige Secuencia o Fundido de colores en la placa, en la RAM
o en ambas. Cada paso tiene dos colores. Puedes partir de Aurora,
Atardecer u Océano, editar hasta seis pasos y elegir una duración de
3 a 30 segundos. En Secuencia el color se mantiene durante el paso y el cambio empieza 800 ms antes del siguiente. Fundido de colores interpola la paleta durante todo el paso.

Los efectos visuales incluyen color fijo, respiración, destello lento, ciclo de color, arcoíris, noche estrellada, estrella multicolor, cometa, marea y apagado. Los efectos espaciales dependen de los LED controlables de cada equipo. El teclado ofrece los 20 modos nativos del AK820, incluidos los reactivos al pulsar. En Teclado puedes cambiar la velocidad y activar Multicolor en los modos compatibles. Configura el teclado por cable. El firmware reproduce el efecto sin recibir cuadros de Aura.

Aplicar guarda el perfil y lo envía a AuraRam sin pedir permisos de
administrador. El servicio restaura el perfil al arrancar y al reanudar.
Las secuencias empiezan desde el primer paso y se reproducen aunque la
interfaz esté cerrada. Los pasos de placa y RAM se envían sin guardar en
la memoria del dispositivo. Para animaciones, el servicio reutiliza las conexiones y envía la RAM por bloques SMBus cuando el controlador lo admite. Verifica esas escrituras al comenzar y usa envíos por byte si el bloque falla. Si hay un dispositivo pendiente, el servicio
vuelve a intentar configurarlo.

## Diagnóstico en PowerShell

    Get-Service AuraRam
    Get-Content 'C:\Program Files\AuraRGB\servicio-ram.log'
    Get-Content 'C:\Program Files\AuraRGB\cambio-ram.log'
    Get-Content 'C:\Program Files\AuraRGB\secuencia.log'
    Get-Content 'C:\Program Files\AuraRGB\cadencia.log'

El primer registro corresponde al arranque o reanudación. El segundo a la
última aplicación manual. El tercero contiene las primeras actualizaciones de
la última animación iniciada. Los mensajes del modo fijo incluyen los
colores enviados y el resultado de la lectura de ambas XPG.

## Instalación y actualización

Requiere Windows, PawnIO y la toolchain de Rust para Windows GNU con WinLibs
en el PATH. Desde la carpeta del proyecto, ejecuta las pruebas y compila.

    cargo +stable-x86_64-pc-windows-gnu test --locked
    cargo +stable-x86_64-pc-windows-gnu build --release --locked
    .\instalar.ps1 -Comprobar

Para instalar o actualizar, cierra Aura desde la bandeja y ejecuta
`instalar.ps1` en PowerShell 7 como administrador con la misma cuenta que usa
Aura. El instalador conserva el perfil y recupera los binarios anteriores
si no puede confirmar el arranque del servicio.

El ejecutable instalado queda en `C:\Program Files\AuraRGB\aura.exe`. El
servicio carga el perfil desde `%APPDATA%\aura\aura.cfg`. El comando
`aura --apply-profile` reaplica el perfil mediante AuraRam.

## Pantalla del AK820 Pro

En **Iluminación → Teclado → Pantalla del teclado**, conecta el teclado por
USB para usar la pantalla. **Sincronizar hora** copia la hora local al reloj
integrado. El teclado mantiene su propio reloj. Usa el menú de la perilla
para elegir la vista de reloj o la imagen personalizada.

**Elegir imagen o GIF** abre PNG, JPEG, BMP o GIF y ajusta el contenido a 128 × 128 sin deformarlo. La vista previa repite los GIF. El teclado admite hasta 140 cuadros por GIF. Los retardos se ajustan al intervalo de 30 a 500 ms por cuadro. **Capturar CPU** mide el uso de CPU durante un intervalo corto y
crea una tarjeta con el porcentaje y la hora de la captura. Revisa la vista
previa y pulsa **Enviar a pantalla** para reemplazar la imagen personalizada.
Mantén el teclado conectado hasta que se confirme la transferencia. La app muestra el progreso y los GIF largos pueden tardar varios minutos.

La tarjeta de CPU es una captura puntual. El firmware documentado guarda
las imágenes en flash y carece de una interfaz temporal de pantalla
verificada para actualizar la CPU continuamente. Aura no sondea ni
actualiza la pantalla mientras está en reposo.

[Protocolo TFT del AK820 Pro](https://github.com/igordev96/AJAZZ-AK820-Pro-Driver/blob/main/docs/01-protocol.md)
