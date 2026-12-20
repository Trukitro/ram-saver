# Cambios

Formato basado en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/). Versiones según [SemVer](https://semver.org/lang/es/).

## [0.16.0] - 2026-12-20

### Añadido
- Ayudas (ⓘ) en cada cifra y término: caché, libre, núcleo y compartida, memoria reservada, CPU, último uso, modo eficiente, reglas y estados de seguridad. Aparecen al pasar el ratón.
- Cada proceso de un programa explica qué hace y qué pasa si lo cierras (pestaña, gráficos, red, audio, extensión, proceso principal…). La confirmación para cerrarlo dice la consecuencia concreta.
- En el desglose de los navegadores, cada grupo explica qué es, cómo ver lo que gasta cada pestaña y cómo saber el nombre de cada extensión.
- Junto al estado de cada programa, el motivo en pocas palabras («Ventana abierta», «Es un servicio», «Desconocido», «Micrófono»…); al pasar el ratón, el motivo completo.
- Optimizar muestra qué haría ahora cada nivel: a cuántos programas se lo pediría y cuánta caché vaciaría.

### Cambiado
- Los programas que no conocemos dicen quién los hizo, si son un servicio y en qué carpeta están, en vez de solo «Programa de …».
- Núcleo y compartida explica cada sección y describe los archivos sin jerga.
- La tendencia junto a la memoria (+29 MB, −51 MB) explica que es el cambio de los últimos 10 minutos.
- El gráfico vacío de un programa explica cuándo tendrá datos.

### Corregido
- En el panel de un programa ya no se repite dos veces lo del micrófono o el sonido.

## [0.15.1] - 2026-12-20

### Corregido
- Al detener un servicio que aún está arrancando, la app explica que hay que esperar un momento en vez de mostrar un código de error de Windows.

### Añadido
- Licencia MIT.
- Pruebas de las funciones de administrador (niveles Profunda y Completa, detener servicios), que se ejecutan aparte con `cargo test -- --ignored admin` desde una consola de administrador.

## [0.15.0] - 2026-12-20

### Añadido
- Tema claro. Por defecto sigue al de Windows; en Ajustes se puede fijar claro u oscuro.
- Interfaz en inglés, con avisos, menú de la bandeja y descripciones de programas incluidos. Sigue el idioma de Windows; quien ya usaba la app la conserva en español y puede cambiarlo en Ajustes.

## [0.14.0] - 2026-12-20

### Añadido
- El icono de la bandeja muestra el porcentaje de RAM en uso, en ámbar al pasar el límite. En Ajustes se puede volver al logo.
- Widget flotante, siempre visible y arrastrable, con el uso, la RAM libre y los últimos dos minutos. Se oculta a pantalla completa.

## [0.13.0] - 2026-12-20

### Añadido
- Mapa de la RAM: cada programa es un bloque del tamaño de lo que usa. Al hacer clic se abre su panel para cerrarlo, frenarlo o ponerle una regla.
- Se puede ver solo lo que está en uso o toda la RAM, con la caché y lo libre.

## [0.12.0] - 2026-12-20

### Añadido
- «¿Necesitas más RAM?» en Historial: una respuesta clara según tu uso real del último mes, cuánto tiempo pasas en cada nivel y qué tamaño te iría bien.
- Módulos instalados, ranuras libres y máximo que admite la placa.

## [0.11.0] - 2026-12-20

### Añadido
- Modo juego: al abrir un juego cierra o frena los programas que elijas y al salir los reabre y los deja como estaban. No toca lo que suena ni una llamada.
- Reconoce solo los juegos de Steam, Epic, GOG, Xbox, EA, Ubisoft y Riot y los que Windows ya conoce; el resto se añade a mano.
- Si el PC o la app se apagan a mitad de la partida, se restaura todo la próxima vez.

## [0.10.0] - 2026-12-20

### Añadido
- Reglas por programa: avisar, poner en modo eficiente o cerrar cuando usa demasiada RAM o lleva rato sin usarse. Nunca se cierra lo que estás usando, suena o está en llamada.
- «Nunca cerrar»: el programa deja de aparecer en las sugerencias y en el cierre rápido.
- Página «Automático» con todas las reglas.

## [0.9.0] - 2026-12-20

### Añadido
- Registro de acciones en Historial: qué se cerró, cuándo y cuánta RAM se recuperó.
- Botón «Reabrir» para volver a abrir lo que se cerró, también apps de la Store.

## [0.8.0] - 2026-12-20

### Añadido
- Gráfico de RAM de cada programa en su panel: última hora, 24 horas y 7 días. Al pasar el ratón muestra cuánto usaba en cada momento.
- Aviso de posible fuga lenta: el programa lleva horas creciendo sin soltar memoria.

## [0.7.0] - 2026-12-20

### Añadido
- Página «Historial»: uso de RAM de las últimas 24 horas, 7 días y 30 días, con los picos marcados y qué programa los causó.
- Media, máximo y tiempo por encima del límite de aviso en cada periodo.
- Quién usó más RAM de media.
- En Ajustes se puede dejar de guardar el historial; desde la propia página se borra entero.

## [0.6.0] - 2026-12-20

### Añadido
- Instalador para el usuario actual, sin administrador, con desinstalación limpia.
- Actualizaciones desde GitHub: avisa si hay versión nueva y la instala con un clic, tras comprobar su huella SHA-256. Se puede desactivar.
- Si la app falla, lo anota en un registro y se vuelve a abrir sola en la bandeja.
- Opción `--quit` para cerrar la copia abierta.

### Corregido
- El ejecutable ya no contiene rutas del equipo donde se compila.

## [0.5.0] - 2026-12-20

### Añadido
- Icono en la bandeja con el uso de RAM, menú rápido y aviso al superar un límite.
- Página de Ajustes y opción de abrir con Windows.

### Cambiado
- Al cerrar la ventana, la app sigue en la bandeja.

## [0.4.0] - 2026-12-20

### Añadido
- Página «Núcleo y compartida»: archivos y librerías por programa, drivers, gráficos y partes internas de Windows.

## [0.3.0] - 2026-12-19

### Añadido
- Detecta programas en llamada o con sonido y deja de sugerir cerrarlos.

## [0.2.0] - 2026-12-19

### Añadido
- Elegir qué pestañas y extensiones del navegador cerrar.
- Aviso cuando un programa se vuelve a abrir solo.

## [0.1.0] - 2026-12-19

Primera versión: resumen, programas, Windows, arranque y optimización de memoria.
