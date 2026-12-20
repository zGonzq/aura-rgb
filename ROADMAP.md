# Checklist de compatibilidad de Aura RGB

El objetivo es ampliar el hardware compatible sin perder el arranque rápido,
el bajo consumo en reposo ni los efectos de los equipos que Aura ya controla.
Cada dispositivo tendrá un conjunto de funciones verificadas. Un ventilador
ARGB, un teclado con RGB por tecla y una RAM con efectos propios pueden
compartir un perfil aunque admitan controles distintos.

Hoy Aura usa controladores directos para ASUS Aura USB, RAM XPG con ENE
AUDA0-E6K5-0101 y AJAZZ AK820 Pro por USB. El servicio restaura el perfil y
reproduce las animaciones de placa y RAM. Esto será la referencia para
comprobar que los cambios conservan el comportamiento actual.

## 1. Separar el motor de los controladores

- [ ] Definir una interfaz común para detectar dispositivos, consultar sus
  capacidades, aplicar un efecto nativo y enviar un cuadro de colores.
- [ ] Describir las capacidades por dispositivo y zona. Incluir color global,
  control por LED, efectos del firmware, pantalla, guardado en hardware e
  intervalo mínimo entre cuadros.
- [ ] Añadir un dispositivo simulado para probar la detección, la desconexión
  y el envío de colores en CI sin hardware.
- [ ] Adaptar primero ASUS, ENE y AK820 a la interfaz. Conservar sus rutas
  comprobadas, los perfiles guardados y la sincronización a 30 cuadros por
  segundo en el equipo de referencia.

**Comprobación.** Los tres equipos actuales aparecen en el catálogo,
restauran sus ajustes y siguen pasando las pruebas. Una prueba simulada
desconecta un dispositivo y confirma que los demás siguen reproduciendo
el efecto.

## 2. Pasar de tres dispositivos fijos a un catálogo

- [ ] Guardar los ajustes por dispositivo y zona. Migrar el perfil actual
  de placa, teclado y RAM cuando se abra por primera vez.
- [ ] Usar identificadores estables y alias locales para distinguir dos
  dispositivos del mismo modelo. Mantener los números de serie fuera de
  informes y registros exportados.
- [ ] Detectar la conexión en caliente y reaplicar el perfil al reconectar.
  Si un controlador solo acepta configuración por cable, mostrar ese estado.
- [ ] Renderizar el mismo efecto según sus capacidades. Una zona de color
  global recibe un color por cuadro, y una zona direccionable recibe un
  color por LED. Si un dispositivo solo admite efectos nativos, indicarlo
  antes de intentar sincronizarlo.

**Comprobación.** Dos teclados iguales conservan colores diferentes tras
reconectarlos, y cada dispositivo muestra únicamente sus controles válidos.

## 3. Ampliar la compatibilidad con adaptadores opcionales

- [ ] Probar Windows Dynamic Lighting mediante HID LampArray. Empieza por
  un teclado o ratón de otra marca y comprueba la prioridad de control de
  Windows. Usa la sesión del usuario si Windows exige que Aura esté activa,
  y verifica por separado qué puede restaurarse antes de iniciar sesión.
- [ ] Probar un cliente del SDK de OpenRGB para equipos que ya reconozca
  OpenRGB. Conectar al servidor local solo cuando se habilite este adaptador.
  Asignar cada dispositivo a un único controlador para evitar escrituras
  simultáneas.
- [ ] Añadir un controlador para un concentrador ARGB USB con protocolo
  documentado y, después, un adaptador opcional para un controlador WLED
  en red con dirección configurada por el usuario.

**Comprobación.** Aura controla al menos un periférico de otra marca y un
concentrador de luces en la misma escena. Con los adaptadores opcionales
desactivados, el núcleo sigue funcionando por su cuenta.

Documentación de referencia. [Windows Dynamic Lighting](https://learn.microsoft.com/en-us/windows/apps/develop/devices-sensors/lighting-dynamic-lamparray),
[SDK de OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/master/Documentation/OpenRGBSDK.md),
[interfaces de WLED](https://kno.wled.ge/interfaces/json-api/).

## 4. Añadir placas, RAM y ARGB por familia verificada

- [ ] Publicar una tabla de compatibilidad con fabricante, modelo o ID USB,
  revisión de firmware, funciones comprobadas y método de conexión.
- [ ] Ampliar placas por familia de controlador. Enumerar los conectores y
  permitir configurar el número y orden de los LED en cada canal dentro de
  los límites admitidos por la placa.
- [ ] Tratar los ventiladores y tiras como zonas del controlador al que
  están conectados. Agrupar dispositivos que repiten la misma señal en
  un concentrador con salidas duplicadas y separar canales independientes
  cuando el controlador permita direccionarlos.
- [ ] Ampliar RAM por chip controlador, generación DDR y firmware
  comprobado. Detectar variantes desconocidas en modo de lectura y reservar
  las escrituras para el controlador de iluminación identificado. Mantener
  el acceso a SPD fuera de esas operaciones.
- [ ] Añadir teclados USB por modelo y revisión. Verificar iluminación
  global, por tecla y pantalla por separado. Cada función queda disponible
  cuando exista un protocolo comprobado para esa variante.

**Comprobación.** Una tira conectada a un canal compatible reproduce una
onda LED por LED. Su número de LED y orden quedan guardados. Un módulo
de RAM no reconocido aparece como tal y no recibe comandos de iluminación.

Documentación de referencia. [manual de un conector ARGB ASUS](https://dlcdnets.asus.com/pub/ASUS/mb/LGA1700/PRIME_B760M-A_WIFI_D4/E20870_PRIME_B760M-A_WIFI_D4_UM_WEB.pdf#page=14).

## 5. Medir estabilidad y peso con cada nuevo soporte

- [ ] Medir CPU, memoria, arranque y latencia de cuadros antes y después en
  el mismo equipo. En reposo, los adaptadores inactivos se quedan sin
  sondeo continuo ni envíos. Mantener las animaciones en un reloj común
  con un límite de frecuencia propio de cada controlador.
- [ ] Inicializar PawnIO solo cuando algún controlador de RAM compatible
  lo necesite. Mantener los periféricos USB y los puentes que lo permitan
  con permisos normales.
- [ ] Probar reinicio, reanudación, reconexión y errores de cada transporte.
  Un dispositivo lento o ausente no debe bloquear la interfaz ni detener
  una escena en los demás.
- [ ] Añadir un informe de diagnóstico exportable con modelo, controlador,
  capacidades y estado. Excluir perfiles, rutas de usuario y números de
  serie por defecto.
- [ ] Mantener pruebas automáticas en Windows para perfiles, simulación y
  empaquetado, más una ficha de pruebas físicas por familia compatible.

**Primer objetivo.** Hacer que el catálogo muestre la placa, la RAM y el
AK820 actuales desde la misma interfaz de control y dejar listo un
adaptador LampArray en modo de detección. Después, controlar con ese
adaptador un periférico de otra marca antes de ampliar SMBus o USB
propietario.

