//! Base de conocimiento: qué es cada programa y qué pasa si lo cierras.
//! Para enseñar a la app un programa nuevo basta con añadir una línea a `APPS`.

use super::classify::Safety::{self, *};

pub struct Known {
    /// Nombre del ejecutable en minúsculas.
    pub exe: &'static str,
    pub name: &'static str,
    pub what: &'static str,
    pub safety: Safety,
    /// Pertenece a Windows aunque no viva en C:\Windows.
    pub windows: bool,
}

const fn app(exe: &'static str, name: &'static str, what: &'static str, safety: Safety) -> Known {
    Known { exe, name, what, safety, windows: false }
}
const fn win(exe: &'static str, name: &'static str, what: &'static str, safety: Safety) -> Known {
    Known { exe, name, what, safety, windows: true }
}

#[rustfmt::skip]
pub static APPS: &[Known] = &[
    // ── Núcleo de Windows ────────────────────────────────────────────────
    win("system", "Núcleo de Windows", "El corazón del sistema operativo y sus drivers.", Protected),
    win("registry", "Registro de Windows", "Guarda en memoria la configuración del sistema.", Protected),
    win("memory compression", "Compresión de memoria", "Comprime datos para que quepa más en la RAM. Te está ayudando.", Protected),
    win("secure system", "Sistema seguro", "Aísla credenciales con virtualización.", Protected),
    win("smss.exe", "Gestor de sesiones", "Arranca las sesiones de usuario.", Protected),
    win("csrss.exe", "Subsistema de Windows", "Cerrarlo provoca una pantalla azul inmediata.", Protected),
    win("wininit.exe", "Inicio de Windows", "Cerrarlo provoca una pantalla azul inmediata.", Protected),
    win("winlogon.exe", "Inicio de sesión", "Gestiona tu sesión: cerrarlo te saca de Windows.", Protected),
    win("services.exe", "Control de servicios", "Gestiona todos los servicios. Cerrarlo reinicia el PC.", Protected),
    win("lsass.exe", "Seguridad local", "Valida contraseñas y permisos. Cerrarlo reinicia el PC.", Protected),
    win("lsaiso.exe", "Seguridad aislada", "Protege tus credenciales.", Protected),
    win("svchost.exe", "Servicios de Windows", "Contenedor de servicios: red, audio, actualizaciones, Bluetooth...", Protected),
    win("dwm.exe", "Gestor de ventanas", "Dibuja todo lo que ves en pantalla.", Protected),
    win("fontdrvhost.exe", "Controlador de fuentes", "Dibuja las letras de forma aislada.", Protected),
    win("audiodg.exe", "Motor de audio", "Procesa el sonido del PC.", Protected),
    win("sihost.exe", "Infraestructura del escritorio", "Da soporte al menú Inicio y la barra de tareas.", Protected),
    win("ctfmon.exe", "Entrada de texto", "Permite escribir y cambiar de idioma.", Protected),
    win("runtimebroker.exe", "Permisos de apps", "Controla los permisos de las apps de la Store.", Protected),
    win("startmenuexperiencehost.exe", "Menú Inicio", "El menú Inicio de Windows.", Protected),
    win("shellexperiencehost.exe", "Interfaz de Windows", "Notificaciones, calendario y paneles.", Protected),
    win("shellhost.exe", "Ajustes rápidos", "Paneles de ajustes rápidos.", Protected),
    win("searchhost.exe", "Búsqueda de Windows", "El cuadro de búsqueda del menú Inicio. Windows lo reabre solo.", Protected),
    win("searchindexer.exe", "Indexador de búsqueda", "Indexa tus archivos para que las búsquedas sean rápidas.", Protected),
    win("applicationframehost.exe", "Marco de apps", "Contiene las ventanas de las apps de la Store.", Protected),
    win("textinputhost.exe", "Teclado y emojis", "Panel de emojis y teclado táctil.", Protected),
    win("dllhost.exe", "Componentes COM", "Ejecuta componentes auxiliares de Windows.", Protected),
    win("taskhostw.exe", "Tareas de Windows", "Ejecuta tareas programadas del sistema.", Protected),
    win("spoolsv.exe", "Cola de impresión", "Gestiona las impresoras.", Protected),
    win("wmiprvse.exe", "Instrumentación (WMI)", "Da información del sistema a otros programas.", Protected),
    win("logonui.exe", "Pantalla de bloqueo", "Pantalla de inicio de sesión.", Protected),
    win("smartscreen.exe", "SmartScreen", "Comprueba que lo que descargas sea seguro.", Protected),
    win("msmpeng.exe", "Antivirus Microsoft Defender", "Te protege de virus en tiempo real.", Protected),
    win("nissrv.exe", "Defender: protección de red", "Bloquea ataques de red.", Protected),
    win("mpdefendercoreservice.exe", "Defender: servicio principal", "Parte del antivirus de Windows.", Protected),
    win("securityhealthservice.exe", "Seguridad de Windows", "Vigila el estado de la protección del PC.", Protected),
    win("vmmemwsl", "Linux (WSL)", "Máquina virtual de WSL. Para liberarla usa «wsl --shutdown» en una terminal.", Protected),
    win("vmmem", "Máquina virtual", "Memoria de una máquina virtual (WSL, Docker o Hyper-V).", Protected),
    win("vmwp.exe", "Máquina virtual Hyper-V", "Ejecuta una máquina virtual. Apágala desde su programa.", Protected),
    win("explorer.exe", "Explorador de Windows", "Escritorio, barra de tareas y carpetas.", Protected),
    // ── Windows opcional ─────────────────────────────────────────────────
    win("widgets.exe", "Widgets", "Panel de noticias y clima. Se vuelve a abrir si lo usas.", Safe),
    win("widgetservice.exe", "Servicio de Widgets", "Actualiza noticias y clima en segundo plano.", Safe),
    win("widgetboard.exe", "Panel de Widgets", "Panel de noticias y clima.", Safe),
    win("phoneexperiencehost.exe", "Enlace Móvil", "Conecta tu teléfono con el PC. Ciérralo si no lo usas.", Safe),
    win("crossdeviceresume.exe", "Continuar entre dispositivos", "Retoma en el PC lo que hacías en el móvil.", Safe),
    win("crossdeviceservice.exe", "Servicio entre dispositivos", "Conecta tu teléfono con el PC.", Safe),
    win("gamebar.exe", "Xbox Game Bar", "Superposición para grabar juegos. Se abre con Win+G.", Safe),
    win("gamebarftserver.exe", "Xbox Game Bar (auxiliar)", "Apoyo de la Game Bar.", Safe),
    win("xboxpcappft.exe", "Xbox (auxiliar)", "Apoyo de la app de Xbox.", Safe),
    win("xboxpcapp.exe", "App de Xbox", "Tienda y biblioteca de juegos.", Safe),
    win("systemsettings.exe", "Configuración", "La app de Configuración. Windows la deja abierta en segundo plano.", Safe),
    win("photos.exe", "Fotos", "Visor de imágenes.", Safe),
    win("calculatorapp.exe", "Calculadora", "La calculadora de Windows.", Safe),
    win("winstore.app.exe", "Microsoft Store", "Tienda de aplicaciones.", Safe),
    win("microsoft.media.player.exe", "Reproductor multimedia", "Reproduce música y video.", Safe),
    win("taskmgr.exe", "Administrador de tareas", "El administrador de tareas clásico.", Safe),
    win("onedrive.exe", "OneDrive", "Sincroniza tus archivos con la nube. Al cerrarlo se pausa hasta reabrirlo.", Safe),
    win("notepad.exe", "Bloc de notas", "Editor de texto.", Caution),
    win("mspaint.exe", "Paint", "Puede tener un dibujo sin guardar.", Caution),
    win("cmd.exe", "Símbolo del sistema", "Consola: puede haber una tarea en marcha.", Caution),
    win("powershell.exe", "PowerShell", "Consola: puede haber una tarea en marcha.", Caution),
    win("conhost.exe", "Consola", "Ventana de consola de otro programa.", Caution),
    // ── Comunicación ─────────────────────────────────────────────────────
    app("ms-teams.exe", "Microsoft Teams", "Chat y reuniones. No recibirás avisos mientras esté cerrado.", Safe),
    app("teams.exe", "Microsoft Teams", "Chat y reuniones. No recibirás avisos mientras esté cerrado.", Safe),
    app("discord.exe", "Discord", "Chat y voz. Si estás en una llamada, se cortará.", Safe),
    app("slack.exe", "Slack", "Chat de trabajo. No recibirás avisos mientras esté cerrado.", Safe),
    app("whatsapp.exe", "WhatsApp", "Mensajería. Los mensajes te seguirán llegando al móvil.", Safe),
    app("whatsapp.root.exe", "WhatsApp", "Mensajería. Los mensajes te seguirán llegando al móvil.", Safe),
    app("telegram.exe", "Telegram", "Mensajería. Los mensajes te seguirán llegando al móvil.", Safe),
    app("signal.exe", "Signal", "Mensajería privada.", Safe),
    app("skype.exe", "Skype", "Llamadas y chat.", Safe),
    app("zoom.exe", "Zoom", "Videollamadas. Si estás en una reunión, saldrás de ella.", Caution),
    app("olk.exe", "Outlook", "Correo. Puede haber un mensaje a medio escribir.", Caution),
    app("outlook.exe", "Outlook", "Correo. Puede haber un mensaje a medio escribir.", Caution),
    app("thunderbird.exe", "Thunderbird", "Correo. Puede haber un mensaje a medio escribir.", Caution),
    // ── Música, juegos y tiendas ─────────────────────────────────────────
    app("spotify.exe", "Spotify", "Música. Se detendrá lo que esté sonando.", Safe),
    app("itunes.exe", "iTunes", "Música y sincronización con iPhone.", Safe),
    app("applemusic.exe", "Apple Music", "Música. Se detendrá lo que esté sonando.", Safe),
    app("vlc.exe", "VLC", "Reproductor de video.", Safe),
    app("steam.exe", "Steam", "Tienda de juegos. Ciérralo si no estás jugando ni descargando.", Safe),
    app("steamwebhelper.exe", "Steam (navegador interno)", "Páginas de la tienda de Steam. Steam lo reabre si hace falta.", Safe),
    app("epicgameslauncher.exe", "Epic Games", "Tienda de juegos. Ciérralo si no estás jugando ni descargando.", Safe),
    app("epicwebhelper.exe", "Epic Games (navegador interno)", "Páginas de la tienda de Epic.", Safe),
    app("eadesktop.exe", "EA App", "Tienda de juegos de EA.", Safe),
    app("ubisoftconnect.exe", "Ubisoft Connect", "Tienda de juegos de Ubisoft.", Safe),
    app("upc.exe", "Ubisoft Connect", "Tienda de juegos de Ubisoft.", Safe),
    app("battle.net.exe", "Battle.net", "Tienda de juegos de Blizzard.", Safe),
    app("riotclientservices.exe", "Riot Client", "Lanzador de juegos de Riot. Ciérralo si no estás jugando.", Safe),
    app("galaxyclient.exe", "GOG Galaxy", "Tienda de juegos de GOG.", Safe),
    app("vgtray.exe", "Riot Vanguard (bandeja)", "Antitrampas. Si lo cierras, tendrás que reiniciar para jugar.", Caution),
    app("vgc.exe", "Riot Vanguard", "Antitrampas. Si lo cierras, tendrás que reiniciar para jugar.", Caution),
    // ── Navegadores ──────────────────────────────────────────────────────
    app("chrome.exe", "Google Chrome", "Navegador. Al reabrirlo puedes recuperar las pestañas con Ctrl+Shift+T.", Caution),
    app("msedge.exe", "Microsoft Edge", "Navegador. Al reabrirlo puedes recuperar las pestañas con Ctrl+Shift+T.", Caution),
    app("firefox.exe", "Mozilla Firefox", "Navegador. Puedes restaurar la sesión anterior desde su menú.", Caution),
    app("brave.exe", "Brave", "Navegador. Al reabrirlo puedes recuperar las pestañas con Ctrl+Shift+T.", Caution),
    app("opera.exe", "Opera", "Navegador. Al reabrirlo puedes recuperar las pestañas con Ctrl+Shift+T.", Caution),
    app("vivaldi.exe", "Vivaldi", "Navegador. Al reabrirlo puedes recuperar las pestañas con Ctrl+Shift+T.", Caution),
    app("msedgewebview2.exe", "Componente web de Edge", "Muestra contenido web dentro de otra aplicación.", Caution),
    // ── Trabajo ──────────────────────────────────────────────────────────
    app("winword.exe", "Microsoft Word", "Guarda tus documentos antes de cerrarlo.", Caution),
    app("excel.exe", "Microsoft Excel", "Guarda tus hojas antes de cerrarlo.", Caution),
    app("powerpnt.exe", "Microsoft PowerPoint", "Guarda tu presentación antes de cerrarlo.", Caution),
    app("onenote.exe", "OneNote", "Notas. Se sincronizan solas.", Caution),
    app("code.exe", "Visual Studio Code", "Editor de código. Al cerrarlo se detienen sus terminales.", Caution),
    app("cursor.exe", "Cursor", "Editor de código. Al cerrarlo se detienen sus terminales.", Caution),
    app("devenv.exe", "Visual Studio", "Entorno de desarrollo. Guarda antes de cerrarlo.", Caution),
    app("claude.exe", "Claude", "Asistente de IA. Puede tener una tarea en marcha.", Caution),
    app("chatgpt.exe", "ChatGPT", "Asistente de IA. Puede tener una tarea en marcha.", Caution),
    app("obsidian.exe", "Obsidian", "Notas. Guarda automáticamente.", Caution),
    app("notion.exe", "Notion", "Notas. Guarda automáticamente en la nube.", Caution),
    app("photoshop.exe", "Adobe Photoshop", "Guarda tu proyecto antes de cerrarlo.", Caution),
    app("docker desktop.exe", "Docker Desktop", "Contenedores. Al cerrarlo se detienen los que estén en marcha.", Caution),
    app("com.docker.backend.exe", "Docker (motor)", "Motor de contenedores: se detendrán los que estén en marcha.", Caution),
    app("ollama.exe", "Ollama", "Modelos de IA locales. Se cortará la respuesta que esté generando.", Caution),
    app("ollama app.exe", "Ollama (bandeja)", "Icono de Ollama junto al reloj.", Caution),
    app("lm studio.exe", "LM Studio", "Modelos de IA locales. Ocupan mucha memoria al cargarse.", Caution),
    app("obs64.exe", "OBS Studio", "Grabación y directos. Si estás grabando, perderás la grabación.", Caution),
    app("windowsterminal.exe", "Terminal de Windows", "Consola: puede haber una tarea en marcha.", Caution),
    app("pwsh.exe", "PowerShell 7", "Consola: puede haber una tarea en marcha.", Caution),
    app("node.exe", "Node.js", "Servidor o herramienta de desarrollo en marcha.", Caution),
    app("python.exe", "Python", "Un script de Python en marcha.", Caution),
    app("pythonw.exe", "Python (segundo plano)", "Un script de Python sin ventana.", Caution),
    app("java.exe", "Java", "Un programa de Java en marcha.", Caution),
    app("javaw.exe", "Java", "Un programa de Java en marcha.", Caution),
    // ── Sincronización y nube ────────────────────────────────────────────
    app("googledrivefs.exe", "Google Drive", "Sincroniza con la nube. Al cerrarlo desaparece su unidad hasta reabrirlo.", Caution),
    app("dropbox.exe", "Dropbox", "Sincroniza con la nube. Al cerrarlo se pausa hasta reabrirlo.", Safe),
    app("icloudservices.exe", "iCloud", "Sincroniza fotos y archivos de Apple.", Safe),
    app("icloudphotos.exe", "Fotos de iCloud", "Sincroniza tus fotos de Apple.", Safe),
    app("iclouddrive.exe", "iCloud Drive", "Sincroniza archivos de Apple.", Safe),
    // ── Ayudantes y actualizadores ───────────────────────────────────────
    app("creative cloud.exe", "Adobe Creative Cloud", "Panel de Adobe. Tus programas de Adobe funcionan sin él.", Safe),
    app("creative cloud ui helper.exe", "Adobe Creative Cloud (auxiliar)", "Interfaz del panel de Adobe.", Safe),
    app("ccxprocess.exe", "Adobe CCX", "Plantillas y extras de Adobe. No es necesario.", Safe),
    app("cclibrary.exe", "Bibliotecas de Adobe", "Sincroniza bibliotecas de Adobe.", Safe),
    app("adobecollabsync.exe", "Adobe Acrobat Sync", "Sincroniza comentarios de PDF. No es necesario.", Safe),
    app("acrotray.exe", "Adobe Acrobat (bandeja)", "Acceso rápido de Acrobat. No es necesario.", Safe),
    app("googleupdate.exe", "Actualizador de Google", "Busca actualizaciones. Se ejecuta solo cuando toca.", Safe),
    app("jusched.exe", "Actualizador de Java", "Busca actualizaciones de Java.", Safe),
    app("nvidia app.exe", "NVIDIA App", "Panel de ajustes de la gráfica. El driver funciona sin él.", Safe),
    app("nvidia overlay.exe", "NVIDIA Overlay", "Superposición para grabar juegos (Alt+Z). El driver funciona sin ella.", Safe),
    app("nvidia share.exe", "NVIDIA Share", "Superposición para grabar juegos (Alt+Z).", Safe),
    app("nvidia web helper.exe", "NVIDIA (auxiliar web)", "Apoyo de GeForce Experience.", Safe),
    app("nvcontainer.exe", "Servicios de NVIDIA", "Apoyo del driver de la gráfica.", Caution),
    app("nvdisplay.container.exe", "Pantalla NVIDIA", "Parte del driver de la gráfica.", Protected),
    app("razer synapse 3.exe", "Razer Synapse", "Luces y macros de Razer. El dispositivo funciona sin él.", Safe),
    app("lghub.exe", "Logitech G HUB", "Ajustes de Logitech. El dispositivo funciona sin la ventana.", Safe),
    app("lghub_agent.exe", "Logitech G HUB (agente)", "Aplica perfiles y macros de Logitech.", Caution),
    app("icue.exe", "Corsair iCUE", "Controla luces y ventiladores Corsair. Podrían volver a su ajuste base.", Caution),
    app("wallpaper32.exe", "Wallpaper Engine", "Fondo de pantalla animado.", Safe),
    app("wallpaper64.exe", "Wallpaper Engine", "Fondo de pantalla animado.", Safe),
    app("ccleaner64.exe", "CCleaner", "Vigilancia en segundo plano. No es necesaria.", Safe),
    app("powertoys.exe", "PowerToys", "Utilidades de Microsoft. Dejarán de funcionar sus atajos.", Safe),
];

pub fn find(exe: &str) -> Option<&'static Known> {
    let exe = exe.to_lowercase();
    APPS.iter().find(|k| k.exe == exe)
}

/// Nombres que el malware suele imitar: solo son legítimos dentro de C:\Windows.
#[rustfmt::skip]
pub const CORE_NAMES: &[&str] = &[
    "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe",
    "dwm.exe", "fontdrvhost.exe", "sihost.exe", "taskhostw.exe", "explorer.exe", "spoolsv.exe",
    "dllhost.exe", "runtimebroker.exe", "ctfmon.exe", "lsaiso.exe", "audiodg.exe", "wmiprvse.exe",
];

/// Fabricantes de seguridad: nunca se sugiere cerrar un antivirus.
#[rustfmt::skip]
pub const SECURITY_VENDORS: &[&str] = &[
    "malwarebytes", "eset", "kaspersky", "bitdefender", "avast", "avg tech", "norton", "gen digital",
    "mcafee", "trend micro", "sophos", "crowdstrike", "sentinelone", "f-secure", "webroot", "panda sec",
];

#[rustfmt::skip]
pub const DRIVER_VENDORS: &[&str] = &[
    "nvidia", "advanced micro devices", "intel", "realtek", "synaptics", "elan micro", "qualcomm", "mediatek",
];

pub struct OptionalService {
    pub name: &'static str,
    pub title: &'static str,
    pub what: &'static str,
}

/// Servicios de Windows que se pueden detener sin romper el sistema.
#[rustfmt::skip]
pub static OPTIONAL_SERVICES: &[OptionalService] = &[
    OptionalService { name: "SysMain", title: "SysMain (Superfetch)", what: "Precarga programas en RAM. En un SSD casi no se nota si lo detienes." },
    OptionalService { name: "WSearch", title: "Búsqueda de Windows", what: "Indexa archivos. Sin él, buscar en carpetas y Outlook es más lento." },
    OptionalService { name: "DiagTrack", title: "Telemetría", what: "Envía datos de uso a Microsoft. No hace falta para usar el PC." },
    OptionalService { name: "MapsBroker", title: "Mapas descargados", what: "Solo sirve si usas mapas sin conexión." },
    OptionalService { name: "XblAuthManager", title: "Inicio de sesión de Xbox", what: "Solo hace falta si juegas con cuenta de Xbox." },
    OptionalService { name: "XblGameSave", title: "Partidas de Xbox", what: "Guarda partidas de Xbox en la nube." },
    OptionalService { name: "XboxNetApiSvc", title: "Red de Xbox", what: "Multijugador de Xbox Live." },
    OptionalService { name: "XboxGipSvc", title: "Accesorios de Xbox", what: "Solo hace falta con mandos o accesorios Xbox." },
    OptionalService { name: "Spooler", title: "Impresión", what: "Detenlo solo si no usas impresora ni «Imprimir a PDF»." },
    OptionalService { name: "Fax", title: "Fax", what: "Envío de faxes." },
    OptionalService { name: "RetailDemo", title: "Modo demostración", what: "Solo se usa en tiendas." },
    OptionalService { name: "WerSvc", title: "Informe de errores", what: "Envía informes de fallos a Microsoft." },
];
