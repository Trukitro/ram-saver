//! Quién está usando el audio ahora mismo: música, vídeos y llamadas.
//!
//! Es la misma información que muestra el mezclador de volumen de Windows. Solo se
//! pregunta qué programa tiene el audio abierto y a qué nivel; nunca se abre el
//! micrófono ni se escucha nada.

use crate::lang::t;
use std::collections::HashMap;
use windows::{
    Win32::{
        Media::Audio::{
            AudioSessionStateActive, DEVICE_STATE_ACTIVE, EDataFlow, Endpoints::IAudioMeterInformation,
            IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eRender,
        },
        System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    },
    core::{Interface, Result},
};

/// Ordenado de menos a más importante.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Audio {
    /// Mantiene el audio abierto, aunque ahora no suene: una llamada en la que nadie habla.
    Open,
    Playing,
    Mic,
}

impl Audio {
    pub fn status(self) -> &'static str {
        match self {
            Audio::Open => t("Audio en uso, ahora en silencio.", "Audio in use, silent right now."),
            Audio::Playing => t("Sonando ahora.", "Playing now."),
            Audio::Mic => t("Usando el micrófono.", "Using the microphone."),
        }
    }
    pub fn tag(self) -> &'static str {
        match self {
            Audio::Open => t("Audio en uso", "Audio in use"),
            Audio::Playing => t("Sonando", "Playing"),
            Audio::Mic => t("Micrófono", "Microphone"),
        }
    }
    pub fn reason(self) -> &'static str {
        match self {
            Audio::Open => t(
                "Tiene el audio en uso: puede ser una llamada en silencio. Al cerrarlo se cortará.",
                "It's using audio: it could be a silent call. Closing it will cut it off.",
            ),
            Audio::Playing => t(
                "Está sonando ahora mismo. Al cerrarlo se cortará.",
                "It's playing right now. Closing it will cut it off.",
            ),
            Audio::Mic => t(
                "Está usando el micrófono: puedes estar en una llamada. Al cerrarlo se cortará.",
                "It's using the microphone: you may be in a call. Closing it will cut it off.",
            ),
        }
    }
}

/// Uso de audio por PID. Si Windows no responde, no hay datos y todo sigue igual.
pub fn read() -> HashMap<u32, Audio> {
    let mut out = HashMap::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(devices) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return out;
        };
        for flow in [eRender, eCapture] {
            let _ = read_flow(&devices, flow, &mut out);
        }
    }
    out
}

unsafe fn read_flow(devices: &IMMDeviceEnumerator, flow: EDataFlow, out: &mut HashMap<u32, Audio>) -> Result<()> {
    unsafe {
        // Todos los dispositivos: los auriculares de Discord pueden no ser los predeterminados.
        let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        for i in 0..list.GetCount()? {
            let sessions = list
                .Item(i)
                .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|m| m.GetSessionEnumerator());
            let Ok(sessions) = sessions else { continue };
            for j in 0..sessions.GetCount().unwrap_or(0) {
                if let Ok((pid, audio)) = sessions.GetSession(j).and_then(|s| usage(&s.cast()?, flow))
                    && let Some(audio) = audio
                {
                    let known = out.entry(pid).or_insert(audio);
                    *known = audio.max(*known);
                }
            }
        }
        Ok(())
    }
}

unsafe fn usage(session: &IAudioSessionControl2, flow: EDataFlow) -> Result<(u32, Option<Audio>)> {
    unsafe {
        let pid = session.GetProcessId()?;
        // PID 0: los sonidos del sistema.
        if pid == 0 || session.GetState()? != AudioSessionStateActive {
            return Ok((pid, None));
        }
        if flow == eCapture {
            return Ok((pid, Some(Audio::Mic)));
        }
        let peak = session.cast::<IAudioMeterInformation>()?.GetPeakValue()?;
        Ok((pid, Some(if peak > 0.0001 { Audio::Playing } else { Audio::Open })))
    }
}
