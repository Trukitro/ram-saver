# RAM Saver

Muestra qué consume la RAM de tu PC con Windows, qué puedes cerrar sin riesgo y te deja hacerlo con un clic.

*A light Windows app that shows what is using your RAM, what is safe to close, and lets you act on it. The interface is available in English and Spanish.*

## Qué hace

- **Resumen:** RAM en uso por tus programas, Windows, núcleo, caché y libre, con sugerencias concretas.
- **Mapa:** cada programa es un bloque del tamaño de lo que usa.
- **Historial:** RAM de las últimas 24 horas, 7 y 30 días, los momentos críticos y quién la ocupaba; también por programa. Incluye un registro de lo que cerró la app, con opción de reabrirlo.
- **¿Necesitas más RAM?:** responde con tu uso real y con los módulos que tienes instalados.
- **Automático:** reglas por programa (avisar, modo eficiente, cerrar o nunca cerrar) y un modo juego que cierra o frena lo que elijas y lo restaura al terminar.
- **Widget flotante:** tu RAM siempre a la vista.
- **Tus programas / Windows:** cada programa agrupa sus procesos y se clasifica como *Seguro*, *Revisar* o *Protegido*, con el motivo.
- **Navegadores:** en Chrome, Edge, Brave, Vivaldi y Opera ves las pestañas con la memoria que declara el navegador, y las extensiones; marcas cuáles cerrar y dejas el resto.
- **Núcleo y compartida:** qué hay en la RAM que no es de un solo programa: archivos y librerías por programa, drivers, gráficos y partes internas de Windows. Lo que Windows no detalla se muestra aparte, sin repartirlo.
- **Bandeja y avisos:** porcentaje en uso junto al reloj y menú rápido; avisa si la RAM se mantiene por encima del límite que elijas (85 % por defecto). Al cerrar la ventana sigue en la bandeja; se cambia en Ajustes, igual que abrirse con Windows.
- **Llamadas y música:** si un programa usa el micrófono o está sonando, pasa a «Revisar», no se sugiere cerrarlo y se pide confirmación. Solo se consulta el mezclador de Windows; no se escucha ni se graba nada.
- **Arranque:** activa o desactiva lo que se abre al encender el PC. No borra nada.
- **Optimizar:** libera memoria sin cerrar programas, en tres niveles, y detiene servicios opcionales hasta el próximo reinicio.
- **Avisos:** programas bloqueados, programas que se reabren solos, posibles fugas de memoria (rápidas y lentas) y procesos que imitan a los de Windows.
- **Tema e idioma:** claro u oscuro, español o inglés.
- **Todo explicado:** cada cifra y cada término tiene su ayuda (ⓘ); cada proceso de un programa dice qué hace y qué pasa si lo cierras; cada programa dice por qué está en *Revisar*; y Optimizar muestra qué haría cada nivel antes de pulsarlo.

Está hecha en Rust con [Slint](https://slint.dev) y dibuja sin GPU ni navegador: la propia app ocupa unos 15 MB de RAM privada.

## Instalar

Descarga `RAM-Saver-Setup.exe` de la [última versión](https://github.com/Trukitro/ram-saver/releases/latest). Se instala solo para tu usuario y no pide administrador. Si prefieres no instalar nada, `ram-saver.exe` funciona tal cual.

Los archivos no están firmados con un certificado, así que Windows puede mostrar «Windows protegió su PC». Puedes comprobar la huella SHA-256 que aparece junto a cada archivo en la página de la versión.

## Privacidad

Todo se queda en tu PC: el historial, el registro y las reglas se guardan en `%LOCALAPPDATA%\RAM Saver` y se pueden borrar desde la app. La única conexión a Internet es preguntar a GitHub, una vez al día, si hay una versión nueva; se desactiva en Ajustes.

## Requisitos

- Windows 10 u 11 de 64 bits
- Para compilar: Rust estable (edición 2024) y las herramientas de C++ de Visual Studio

## Uso

```powershell
cargo run --release            # abre la app
cargo test                     # pruebas
cargo test -- --ignored admin  # pruebas de administrador (consola elevada)
.\build-release.ps1            # ejecutable e instalador en .\dist (necesita Inno Setup 6)
.\target\release\ram-saver.exe --report | more   # el análisis en texto
```

No necesita administrador, salvo para las optimizaciones *Profunda* y *Completa*, detener servicios y cambiar el arranque de todos los usuarios.

## Cómo decide si algo es seguro

1. Lo que Windows marca como crítico, los antivirus y los componentes del sistema están **protegidos**: no se ofrece cerrarlos y el motor también se niega.
2. Lo catalogado en `src/engine/kb.rs` usa su ficha. Para añadir un programa basta una línea.
3. Lo desconocido siempre es **Revisar**, nunca *Seguro*.

Al cerrar, primero se pide por las buenas. Si el programa deja una ventana abierta (por ejemplo, para guardar), se respeta.

## Estructura

| Ruta | Contenido |
|---|---|
| `src/engine/` | Lectura del sistema, clasificación, análisis y acciones |
| `src/ui.rs` | Puente entre el motor y la interfaz |
| `ui/` | Interfaz en Slint e iconos SVG |
| `lang/` | Textos en inglés de la interfaz y de las tablas |
| `installer/` | Instalador (Inno Setup) |
| `assets/logo.svg` | Logo; el `.ico` del ejecutable se genera desde aquí al compilar |

Los cambios de cada versión están en [CHANGELOG.md](CHANGELOG.md).

## Licencia

[MIT](LICENSE).
