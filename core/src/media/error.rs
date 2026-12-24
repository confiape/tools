#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidUrl,
    Unsupported,
    Playlist,
    NoMedia,
    NotFound,
    Private,
    Members,
    Login,
    Age,
    Region,
    Protected,
    Live,
    BotCheck,
    RateLimited,
    Rejected,
    /// The site only shows it in its own page.
    OnlyThere,
    Network,
    DiskFull,
    CannotSave,
    CannotConvert,
    /// The page could not be understood: the site probably changed.
    Outdated,
    Busy,
    Cancelled,
    Other,
}

impl ErrorCode {
    /// What happened and, when there is something to do, what to do about it.
    fn message(self) -> &'static str {
        match self {
            Self::InvalidUrl => "Pega un enlace completo que empiece por http:// o https://.",
            Self::Unsupported => "Este sitio o esta página no son compatibles.",
            Self::Playlist => "La lista está vacía, es privada o no existe.",
            Self::NoMedia => "No hay ningún video ni audio en este enlace.",
            Self::NotFound => "El video no está disponible. Puede que lo hayan borrado o que el enlace esté mal.",
            Self::Private => "El video es privado. Esta herramienta solo descarga videos públicos.",
            Self::Members => "El video es solo para miembros o suscriptores del canal.",
            Self::Login => "El sitio exige iniciar sesión para ver este contenido, y esta herramienta no usa cuentas.",
            Self::Age => "El video tiene restricción de edad y exige iniciar sesión.",
            Self::Region => "El video no está disponible en tu país.",
            Self::Protected => "El video está protegido con DRM y no se puede descargar.",
            Self::Live => "Es una transmisión en directo o que aún no empieza. Vuelve a probar cuando termine.",
            Self::BotCheck => "El sitio pide comprobar que no eres un robot. Espera un rato o prueba desde otra red.",
            Self::RateLimited => "El sitio recibió demasiadas peticiones desde esta red. Espera un rato y vuelve a probar.",
            Self::Rejected => "El sitio rechazó la descarga. Vuelve a probar en unos minutos.",
            Self::OnlyThere => "El sitio solo deja ver este video en su propia página.",
            Self::Network => "No se pudo conectar. Revisa tu conexión a internet y vuelve a probar.",
            Self::DiskFull => "No queda espacio en el disco.",
            Self::CannotSave => "No se pudo guardar el archivo en Descargas.",
            Self::CannotConvert => "El audio se descargó, pero no se pudo pasar a MP3. Prueba con el audio original.",
            Self::Outdated => "No se pudo leer esta página. Puede que el sitio haya cambiado; si pasa con todos sus videos, hará falta una versión nueva de la app.",
            Self::Busy => "Ya hay una descarga en curso.",
            Self::Cancelled => "Cancelado.",
            Self::Other => "No se pudo completar la operación.",
        }
    }
}

/// A failure as shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaError {
    pub code: ErrorCode,
    pub message: &'static str,
    /// The original message, usually in English.
    pub detail: Option<String>,
}

impl MediaError {
    pub fn new(code: ErrorCode) -> Self {
        MediaError { code, message: code.message(), detail: None }
    }

    pub fn with_detail(code: ErrorCode, detail: impl ToString) -> Self {
        MediaError { detail: Some(detail.to_string()), ..Self::new(code) }
    }

    /// For failures while writing files. A full disk has its own message.
    pub fn from_io(error: &std::io::Error) -> Self {
        let code = match error.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => ErrorCode::DiskFull,
            _ => ErrorCode::CannotSave,
        };
        Self::with_detail(code, error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_full_disk_from_other_write_errors() {
        let full = MediaError::from_io(&std::io::ErrorKind::StorageFull.into());
        assert_eq!(full.code, ErrorCode::DiskFull);
        let denied = MediaError::from_io(&std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(denied.code, ErrorCode::CannotSave);
        assert!(denied.detail.is_some());
    }
}
