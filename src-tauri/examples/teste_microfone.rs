//! Abre (e descarta) um fluxo de captura WASAPI do microfone padrão por 5 s, sem ler nem
//! gravar áudio, só para o detector de privacidade acusar. Rode junto com teste_sistema
//! (o próprio processo do Beiral é ignorado pelo detector, por isso um processo separado).
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

fn main() -> windows::core::Result<()> {
    // SAFETY: COM inicializado nesta thread; o fluxo é aberto, parado e solto aqui mesmo.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = e.GetDefaultAudioEndpoint(eCapture, eConsole)?;
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let fmt = c.GetMixFormat()?;
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, fmt, None)?;
        c.Start()?;
        println!("captura aberta por 5 s (nada é gravado)");
        std::thread::sleep(std::time::Duration::from_secs(5));
        c.Stop()?;
        println!("captura fechada");
    }
    Ok(())
}
