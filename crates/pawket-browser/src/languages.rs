//! The phone's page in the phone's own language. The words are written in
//! English where they are used; this has the same words in the others.
//! App and button names are the ones Apple uses in each language, because
//! that is what a person has to find on the screen.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Spanish,
    Spain,
    Brazil,
    Portugal,
}

impl Language {
    /// By the tag a browser gives, such as `es-MX`.
    pub fn of(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase().replace('_', "-");
        match tag.split('-').next() {
            Some("es") if tag == "es-es" => Language::Spain,
            Some("es") => Language::Spanish,
            Some("pt") if tag == "pt-pt" => Language::Portugal,
            Some("pt") => Language::Brazil,
            _ => Language::English,
        }
    }

    /// For the page, so that a screen reader pronounces it right.
    pub fn tag(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Spanish => "es",
            Language::Spain => "es-ES",
            Language::Brazil => "pt-BR",
            Language::Portugal => "pt-PT",
        }
    }

    /// The same words in this language. What isn't known stays as it is: a
    /// title, or something a site said.
    pub fn say(self, english: &str) -> String {
        if self == Language::English {
            return english.to_owned();
        }
        let exact = WORDS.iter().find(|(words, ..)| *words == english);
        if let Some(entry) = exact {
            return self.pick(entry);
        }
        WORDS
            .iter()
            .filter(|(words, ..)| words.contains(GAP))
            .find_map(|entry| Some(fill(&self.pick(entry), &gaps(entry.0, english)?)))
            .unwrap_or_else(|| english.to_owned())
    }

    fn pick(self, (_, spanish, brazil): &(&str, &str, &str)) -> String {
        let (words, changes): (&str, &[(&str, &str)]) = match self {
            Language::English | Language::Spanish => (spanish, &[]),
            Language::Spain => (spanish, IN_SPAIN),
            Language::Brazil => (brazil, &[]),
            Language::Portugal => (brazil, IN_PORTUGAL),
        };
        changes.iter().fold(words.to_owned(), |words, (from, to)| {
            words.replace(from, to)
        })
    }
}

/// Stands for a number, a title or a reason.
const GAP: &str = "{}";

/// What stands in the gaps of `pattern` when `words` were made from it.
fn gaps<'a>(pattern: &str, words: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = pattern.split(GAP).peekable();
    let mut rest = words.strip_prefix(parts.next()?)?;
    let mut found = Vec::new();
    while let Some(part) = parts.next() {
        let is_last = parts.peek().is_none();
        let at = if is_last {
            rest.len()
                .checked_sub(part.len())
                .filter(|_| rest.ends_with(part))
        } else {
            rest.find(part)
        }?;
        found.push(&rest[..at]);
        rest = &rest[at + part.len()..];
    }
    Some(found)
}

fn fill(pattern: &str, found: &[&str]) -> String {
    let mut words = String::new();
    for (index, part) in pattern.split(GAP).enumerate() {
        if index > 0 {
            words.push_str(found.get(index - 1).unwrap_or(&""));
        }
        words.push_str(part);
    }
    words
}

/// Where Spain says it differently.
const IN_SPAIN: &[(&str, &str)] = &[
    ("tu computadora", "tu ordenador"),
    ("video", "vídeo"),
    ("Video", "Vídeo"),
    ("Agrega", "Añade"),
];

/// Where Portugal says it differently, in the order to change it.
const IN_PORTUGAL: &[(&str, &str)] = &[
    ("ao outro app", "à outra app"),
    ("outro app", "outra app"),
    ("no app Fotos", "na app Fotografias"),
    ("no Fotos", "nas Fotografias"),
    ("o app", "a app"),
    ("celular", "telemóvel"),
    ("câmera", "câmara"),
    ("Compartilhar", "Partilhar"),
    ("Arquivo", "Ficheiro"),
    ("arquivo", "ficheiro"),
    ("em Downloads", "em Descargas"),
    ("Downloads", "Descargas"),
    ("Baixar", "Descarregar"),
    ("Salvar Vídeo", "Guardar vídeo"),
    ("Salvar Imagem", "Guardar imagem"),
    ("Salvar", "Guardar"),
    ("salvar", "guardar"),
    ("Salve", "Guarde"),
    ("Salvo", "Guardado"),
    ("salvo", "guardado"),
    ("você quer", "quer"),
    ("Pular", "Saltar"),
    ("Pule", "Salte"),
    ("Procurando", "A procurar"),
    ("Começando", "A começar"),
    ("Preparando", "A preparar"),
    ("Parando", "A parar"),
    ("conexão", "ligação"),
    ("de novo", "outra vez"),
];

/// English, Spanish, Portuguese as in Brazil.
#[rustfmt::skip]
const WORDS: &[(&str, &str, &str)] = &[
    // Step by step.
    ("Step {} of 3", "Paso {} de 3", "Passo {} de 3"),
    ("Done", "Listo", "Pronto"),
    ("Connect this phone", "Conecta este teléfono", "Conecte este celular"),
    ("On your computer, open Pawket and press More. Then point this phone’s camera at the code.",
     "En tu computadora, abre Pawket y pulsa More. Luego apunta la cámara de este teléfono al código.",
     "No computador, abra o Pawket e clique em More. Depois aponte a câmera deste celular para o código."),
    ("Paste your link", "Pega tu enlace", "Cole o link"),
    ("In YouTube, TikTok or any other app, tap Share, then Copy link.",
     "En YouTube, TikTok o cualquier otra app, toca Compartir y luego Copiar enlace.",
     "No YouTube, no TikTok ou em qualquer outro app, toque em Compartilhar e depois em Copiar link."),
    ("When your phone asks, tap Paste again.", "Si te pregunta, toca Pegar otra vez.", "Se ele perguntar, toque em Colar de novo."),
    ("Your link goes here", "Tu enlace va aquí", "O link vai aqui"),
    ("Hold here, then tap Paste", "Mantén pulsado y toca Pegar", "Segure aqui e toque em Colar"),
    ("Paste", "Pegar", "Colar"),
    ("That’s not a link. Go back to the other app, tap Share, then Copy link.",
     "Eso no es un enlace. Vuelve a la otra app, toca Compartir y luego Copiar enlace.",
     "Isso não é um link. Volte ao outro app, toque em Compartilhar e depois em Copiar link."),
    ("Nothing was pasted. Tap Paste, then tap the small Paste that pops up.",
     "No se pegó nada. Toca Pegar y luego el pequeño Pegar que aparece.",
     "Nada foi colado. Toque em Colar e depois no pequeno Colar que aparece."),
    ("Finding it", "Buscándolo", "Procurando"),
    ("This takes a few seconds.", "Tarda unos segundos.", "Demora alguns segundos."),
    ("Use a different link", "Usar otro enlace", "Usar outro link"),
    ("Pick one to save", "Elige cuál guardar", "Escolha qual salvar"),
    ("Found it", "Encontrado", "Encontrado"),
    ("Video or song?", "¿Video o canción?", "Vídeo ou música?"),
    ("What do you want?", "¿Qué quieres guardar?", "O que você quer salvar?"),
    ("Getting it ready", "Preparándolo", "Preparando"),
    ("Keep this page open.", "Deja esta página abierta.", "Deixe esta página aberta."),
    ("When your iPhone asks, tap Download.", "Cuando tu iPhone pregunte, toca Descargar.", "Quando o iPhone perguntar, toque em Baixar."),
    ("Waiting its turn", "Esperando su turno", "Esperando a vez"),
    ("Starting", "Empezando", "Começando"),
    ("On its way", "En camino", "A caminho"),
    ("Almost done", "Casi listo", "Quase pronto"),
    ("Cancel", "Cancelar", "Cancelar"),
    ("It’s ready", "Ya está listo", "Está pronto"),
    ("Save to this phone", "Guardar en este teléfono", "Salvar neste celular"),
    ("Save to this phone: {}", "Guardar en este teléfono: {}", "Salvar neste celular: {}"),
    ("Skip this one", "Omitir este", "Pular este"),
    ("Put it in your Photos", "Ponlo en Fotos", "Coloque no app Fotos"),
    ("Play your song", "Escucha tu canción", "Ouça a sua música"),
    ("Where to find it", "Dónde encontrarlo", "Onde encontrar"),
    ("Open the Files app, then Downloads.", "Abre la app Archivos y luego Descargas.", "Abra o app Arquivos e depois Downloads."),
    ("Tap your video.", "Toca tu video.", "Toque no seu vídeo."),
    ("Tap Share, then Save Video.", "Toca Compartir y luego Guardar video.", "Toque em Compartilhar e depois em Salvar Vídeo."),
    ("Tap your photo.", "Toca tu foto.", "Toque na sua foto."),
    ("Tap Share, then Save Image.", "Toca Compartir y luego Guardar imagen.", "Toque em Compartilhar e depois em Salvar Imagem."),
    ("Tap your song.", "Toca tu canción.", "Toque na sua música."),
    ("Didn’t get it? Save it again", "¿No llegó? Guárdalo otra vez", "Não chegou? Salve de novo"),
    ("Save something else", "Guardar otra cosa", "Salvar outra coisa"),
    ("{} of {} ready", "{} de {} listos", "{} de {} prontos"),
    ("Keep this page open. Tap each one to save it to this phone.",
     "Deja esta página abierta. Toca cada uno para guardarlo en este teléfono.",
     "Deixe esta página aberta. Toque em cada um para salvar neste celular."),
    ("Tap each one to save it to this phone.", "Toca cada uno para guardarlo en este teléfono.", "Toque em cada um para salvar neste celular."),
    ("Cancel the rest", "Cancelar el resto", "Cancelar o resto"),
    ("Skip the rest", "Omitir el resto", "Pular o resto"),
    ("All saved", "Todo guardado", "Tudo salvo"),
    ("They’re in the Files app, under Downloads.", "Están en la app Archivos, en Descargas.", "Estão no app Arquivos, em Downloads."),
    ("Saved", "Guardado", "Salvo"),
    ("Ready to save to this phone", "Listo para guardar en este teléfono", "Pronto para salvar neste celular"),
    ("Couldn’t save", "No se pudo guardar", "Não foi possível salvar"),
    ("All {} files saved.", "Los {} archivos están guardados.", "Os {} arquivos estão salvos."),
    ("Finished. {} saved, {} didn’t work.", "Terminado. {} guardados, {} fallaron.", "Terminado. {} salvos, {} falharam."),
    ("Earlier saves", "Guardados antes", "Salvos antes"),

    // When something goes wrong.
    ("That didn’t work", "Eso no funcionó", "Isso não funcionou"),
    ("Try again", "Intentar de nuevo", "Tentar de novo"),
    ("Try again: {}", "Intentar de nuevo: {}", "Tentar de novo: {}"),
    ("Can’t reach your computer", "Sin conexión con tu computadora", "Sem conexão com o computador"),
    ("Can’t reach your computer. Check that Pawket is open on it, and that this phone is on the same Wi-Fi.",
     "No encuentro tu computadora. Comprueba que tenga Pawket abierto y que este teléfono use el mismo Wi-Fi.",
     "O computador não respondeu. Veja se o Pawket está aberto nele e se este celular está no mesmo Wi-Fi."),
    ("The save stopped before it was done.", "Se detuvo antes de terminar.", "Parou antes de terminar."),
    ("That link doesn’t look right. Use a full link starting with https://", "Ese enlace no parece correcto. Usa uno completo que empiece por https://", "Esse link não parece certo. Use um link completo que comece com https://"),
    ("Pawket only saves from public websites, so it can’t open that link.", "Pawket solo guarda de sitios web públicos, así que no puede abrir ese enlace.", "O Pawket só salva de sites públicos, por isso não pode abrir esse link."),
    ("This network needs a proxy, which Pawket doesn’t support yet. Try a different network.", "Esta red necesita un proxy, y Pawket todavía no los admite. Prueba con otra red.", "Esta rede precisa de um proxy, e o Pawket ainda não funciona com isso. Tente outra rede."),
    ("Couldn’t reach that site. Check the link and your connection. ({})", "No se pudo abrir ese sitio. Revisa el enlace y tu conexión. ({})", "Não foi possível abrir esse site. Confira o link e a sua conexão. ({})"),
    ("That site answered with an error ({}). The link may be wrong or private.", "Ese sitio respondió con un error ({}). El enlace puede ser incorrecto o privado.", "Esse site respondeu com um erro ({}). O link pode estar errado ou ser privado."),
    ("That link redirects too many times to follow.", "Ese enlace lleva a otro demasiadas veces.", "Esse link leva a outro vezes demais."),
    ("No files found on that page. Try a direct link to the video, audio or image.", "No hay archivos en esa página. Prueba con un enlace directo al video, la canción o la foto.", "Não há arquivos nessa página. Tente um link direto para o vídeo, a música ou a foto."),
    ("No files found at that link.", "No hay archivos en ese enlace.", "Não há arquivos nesse link."),
    ("That link didn’t return a video, audio or image file.", "Ese enlace no llevó a un video, una canción o una foto.", "Esse link não levou a um vídeo, uma música ou uma foto."),
    ("That’s too big for Pawket. The limit here is {} MB.", "Es demasiado grande para Pawket. El límite es de {} MB.", "É grande demais para o Pawket. O limite é de {} MB."),
    ("That file is no longer listed. Find the link’s files again and pick one.", "Ese archivo ya no está en la lista. Busca el enlace otra vez y elige uno.", "Esse arquivo não está mais na lista. Busque o link de novo e escolha um."),
    ("Couldn’t convert this file. Check that the source has the required tracks and try saving the original.", "No se pudo convertir este archivo. Prueba a guardar el original.", "Não foi possível converter este arquivo. Tente salvar o original."),
    ("{} links need yt-dlp, which isn’t on this computer. Run “{}” in a terminal, then start Pawket again.", "Los enlaces de {} necesitan yt-dlp, que no está en tu computadora. Ejecuta “{}” en una terminal y vuelve a abrir Pawket.", "Os links de {} precisam do yt-dlp, que não está no seu computador. Execute “{}” em um terminal e abra o Pawket de novo."),
    ("{} links need yt-dlp, which isn’t on this computer. Install FFmpeg with your package manager and run “{}”, then start Pawket again.", "Los enlaces de {} necesitan yt-dlp, que no está en tu computadora. Instala FFmpeg con tu gestor de paquetes, ejecuta “{}” y vuelve a abrir Pawket.", "Os links de {} precisam do yt-dlp, que não está no seu computador. Instale o FFmpeg com o seu gerenciador de pacotes, execute “{}” e abra o Pawket de novo."),
    ("This needs FFmpeg, which isn’t on this computer or didn’t work. Run “{}” in a terminal, then start Pawket again.", "Esto necesita FFmpeg, que no está en tu computadora o no funcionó. Ejecuta “{}” en una terminal y vuelve a abrir Pawket.", "Isto precisa do FFmpeg, que não está no seu computador ou não funcionou. Execute “{}” em um terminal e abra o Pawket de novo."),
    ("This needs FFmpeg, which isn’t on this computer or didn’t work. Install it with your package manager, then start Pawket again.", "Esto necesita FFmpeg, que no está en tu computadora o no funcionó. Instálalo con tu gestor de paquetes y vuelve a abrir Pawket.", "Isto precisa do FFmpeg, que não está no seu computador ou não funcionou. Instale com o seu gerenciador de pacotes e abra o Pawket de novo."),
    ("{} links don’t work with Pawket yet. X posts, direct file links and ordinary web pages do.", "Los enlaces de {} todavía no funcionan con Pawket.", "Os links de {} ainda não funcionam com o Pawket."),
    ("That site is asking us to slow down. Wait a minute and try again.", "Ese sitio pide ir más despacio. Espera un minuto e inténtalo de nuevo.", "Esse site pede para ir mais devagar. Espere um minuto e tente de novo."),
    ("Couldn’t save the file: {}", "No se pudo guardar el archivo: {}", "Não foi possível salvar o arquivo: {}"),
    ("Couldn’t read that link.", "No se pudo leer ese enlace.", "Não foi possível ler esse link."),
    ("Couldn’t read that link: {}", "No se pudo leer ese enlace: {}", "Não foi possível ler esse link: {}"),
    ("This video is DRM-protected, so it can’t be saved.", "Este video está protegido con DRM y no se puede guardar.", "Este vídeo está protegido por DRM e não dá para salvar."),
    ("X only shows this post to people who are signed in. {}", "X solo muestra esta publicación a quien inicia sesión. {}", "O X só mostra este post para quem entrou na conta. {}"),
    ("Pawket is looking up three links already. Try again in a moment.", "Pawket ya está buscando tres enlaces. Inténtalo de nuevo en un momento.", "O Pawket já está procurando três links. Tente de novo daqui a pouco."),
    ("Pawket is busy with three things already. Try again in a moment.", "Pawket ya está ocupado con tres cosas. Inténtalo de nuevo en un momento.", "O Pawket já está ocupado com três coisas. Tente de novo daqui a pouco."),
    ("Hang on, Pawket is busy. Try again in a moment.", "Espera, Pawket está ocupado. Inténtalo de nuevo en un momento.", "Espere, o Pawket está ocupado. Tente de novo daqui a pouco."),
    ("Pawket took too long to answer. Check it’s running, then try again.", "Pawket tardó demasiado en responder. Comprueba que esté abierto e inténtalo de nuevo.", "O Pawket demorou demais para responder. Veja se está aberto e tente de novo."),
    ("Something went wrong reading that link. Please try again.", "Algo falló al leer ese enlace. Inténtalo de nuevo.", "Algo deu errado ao ler esse link. Tente de novo."),
    ("Something went wrong (error {}). Please try again.", "Algo falló (error {}). Inténtalo de nuevo.", "Algo deu errado (erro {}). Tente de novo."),
    ("That download didn’t work. Please try again.", "Eso no se pudo guardar. Inténtalo de nuevo.", "Não foi possível salvar. Tente de novo."),
    ("That file has expired. Save it again.", "Ese archivo caducó. Guárdalo otra vez.", "Esse arquivo expirou. Salve de novo."),
    ("That file is no longer here. Save it again.", "Ese archivo ya no está aquí. Guárdalo otra vez.", "Esse arquivo não está mais aqui. Salve de novo."),
    ("Pawket no longer has that download. Start it again.", "Pawket ya no tiene ese archivo. Empieza otra vez.", "O Pawket não tem mais esse arquivo. Comece de novo."),
    ("Interrupted when Pawket stopped. Retry to download again.", "Se interrumpió cuando Pawket se cerró. Inténtalo de nuevo.", "Parou quando o Pawket foi fechado. Tente de novo."),
    ("That list of files is out of date. Press Find again.", "Esa lista ya no es válida. Pega el enlace otra vez.", "Essa lista não vale mais. Cole o link de novo."),
    ("Couldn’t show the files. Reload the page and try again.", "No se pudieron mostrar los archivos. Recarga la página e inténtalo de nuevo.", "Não foi possível mostrar os arquivos. Recarregue a página e tente de novo."),
    ("Couldn’t read the download queue. Reload this page to reconnect.", "Se perdió la conexión con Pawket. Recarga esta página.", "A conexão com o Pawket caiu. Recarregue esta página."),

    // What Pawket is doing.
    ("Looking for files…", "Buscando archivos…", "Procurando arquivos…"),
    ("Starting…", "Empezando…", "Começando…"),
    ("Stopping…", "Parando…", "Parando…"),
    ("Ready to save.", "Listo para guardar.", "Pronto para salvar."),
    ("Found 1 file.", "Hay 1 archivo.", "Há 1 arquivo."),
    ("Found {} files. Pick one to save.", "Hay {} archivos. Elige cuál guardar.", "Há {} arquivos. Escolha qual salvar."),
    ("Only the first {} entries are listed.", "Solo se muestran los primeros {}.", "Só aparecem os primeiros {}."),
    ("Download cancelled.", "Cancelado.", "Cancelado."),
    ("{} downloads cancelled.", "{} cancelados.", "{} cancelados."),
    ("Nothing was left to stop.", "No quedaba nada que parar.", "Não havia mais nada para parar."),

    // What to save.
    ("Find", "Buscar", "Buscar"),
    ("Save", "Guardar", "Salvar"),
    ("Save all", "Guardar todo", "Salvar tudo"),
    ("Save video", "Guardar video", "Salvar vídeo"),
    ("Save song", "Guardar canción", "Salvar música"),
    ("Save photo", "Guardar foto", "Salvar foto"),
    ("Save videos", "Guardar videos", "Salvar vídeos"),
    ("Save songs", "Guardar canciones", "Salvar músicas"),
    ("Save photos", "Guardar fotos", "Salvar fotos"),
    ("Save files", "Guardar archivos", "Salvar arquivos"),
    ("Save 1 video", "Guardar 1 video", "Salvar 1 vídeo"),
    ("Save 1 song", "Guardar 1 canción", "Salvar 1 música"),
    ("Save 1 photo", "Guardar 1 foto", "Salvar 1 foto"),
    ("Save 1 file", "Guardar 1 archivo", "Salvar 1 arquivo"),
    ("Save {} videos", "Guardar {} videos", "Salvar {} vídeos"),
    ("Save {} songs", "Guardar {} canciones", "Salvar {} músicas"),
    ("Save {} photos", "Guardar {} fotos", "Salvar {} fotos"),
    ("Save {} files", "Guardar {} archivos", "Salvar {} arquivos"),
    ("Select something to save", "Elige algo para guardar", "Escolha algo para salvar"),
    ("More choices", "Más opciones", "Mais opções"),
    ("Available files", "Archivos disponibles", "Arquivos disponíveis"),
    ("What to save", "Qué guardar", "O que salvar"),
    ("Save as", "Guardar como", "Salvar como"),
    ("Select all", "Elegir todo", "Escolher tudo"),
    ("{} items", "{} en total", "{} no total"),
    ("Video", "Video", "Vídeo"),
    ("Video {}", "Video {}", "Vídeo {}"),
    ("Audio", "Audio", "Áudio"),
    ("Audio {}", "Audio {}", "Áudio {}"),
    ("Photo", "Foto", "Foto"),
    ("Photo {}", "Foto {}", "Foto {}"),
    ("Best", "La mejor", "A melhor"),
    ("Quality", "Calidad", "Qualidade"),
    ("Format", "Formato", "Formato"),
    ("Sound", "Sonido", "Som"),
    ("{} · with sound", "{} · con sonido", "{} · com som"),
    ("Plays everywhere", "Compatible con todo", "Compatível com tudo"),
    ("Some players can’t open this version.", "Algunos reproductores no abren esta versión.", "Alguns aparelhos não abrem esta versão."),
    ("This quality already plays everywhere.", "Esta calidad ya es compatible con todo.", "Esta qualidade já é compatível com tudo."),
    ("This quality has no sound.", "Esta calidad no tiene sonido.", "Esta qualidade não tem som."),
    ("No other version at this quality.", "No hay otra versión con esta calidad.", "Não há outra versão com esta qualidade."),
    ("Takes a bit longer.", "Tarda un poco más.", "Demora um pouco mais."),
    ("Much bigger file.", "Archivo mucho más grande.", "Arquivo bem maior."),

    // Written on the page itself, some of it in pieces.
    ("Skip to the link box", "Ir a la casilla del enlace", "Ir para a caixa do link"),
    ("Pawket by repo.ing, home", "Pawket de repo.ing, inicio", "Pawket da repo.ing, início"),
    ("by", "de", "da"),
    ("Download media", "Guardar archivos", "Salvar arquivos"),
    ("Link to save", "Enlace para guardar", "Link para salvar"),
    ("Add Pawket to your Share button", "Agrega Pawket a tu botón Compartir", "Adicione o Pawket ao botão Compartilhar"),
    ("Skip these steps next time", "Evita estos pasos la próxima vez", "Pule estes passos da próxima vez"),
    ("Save from any app, with videos straight in your Photos. You do this once.",
     "Guarda desde cualquier app, con los videos directamente en Fotos. Se hace una sola vez.",
     "Salve de qualquer app, com os vídeos direto no Fotos. É só fazer uma vez."),
    ("Get the shortcut", "Obtener el atajo", "Obter o atalho"),
    ("When your iPhone asks, tap", "Cuando tu iPhone pregunte, toca", "Quando o iPhone perguntar, toque em"),
    ("Download", "Descargar", "Baixar"),
    ("Open the", "Abre la app", "Abra o app"),
    ("Files", "Archivos", "Arquivos"),
    ("app, then", ", luego", ", depois"),
    ("Downloads", "Descargas", "Downloads"),
    (", and tap", "y toca", "e toque em"),
    ("When it asks for your code, hold the box and tap", "Cuando pida tu código, mantén pulsada la casilla y toca", "Quando pedir o código, segure a caixa e toque em"),
    (". It’s already copied.", ". Ya está copiado.", ". Ele já está copiado."),
    ("From now on, in any app, tap", "Desde ahora, en cualquier app, toca", "A partir de agora, em qualquer app, toque em"),
    ("Share", "Compartir", "Compartilhar"),
    (", then", "y luego", "e depois em"),
    ("Your code", "Tu código", "O código"),
    ("Copy the code again", "Copiar el código otra vez", "Copiar o código de novo"),
    ("Your code is copied.", "Tu código está copiado.", "O código foi copiado."),
    ("Press and hold the code to copy it.", "Mantén pulsado el código para copiarlo.", "Segure o código para copiar."),
];

/// A piece of a sentence that is written around a word in bold, with the
/// space each side needs in this language.
pub fn piece(language: Language, english: &str) -> String {
    let words = english.trim();
    if words.is_empty() {
        return english.to_owned();
    }
    let said = language.say(words);
    if said == words {
        return english.to_owned();
    }
    let is_mark = |letter: Option<char>| letter.is_some_and(|it| ",.".contains(it));
    let was_mark = is_mark(words.chars().next());
    // "Files app, then" becomes "Archivos, luego"; ", and tap", " y toca".
    let before = match is_mark(said.chars().next()) {
        true => "",
        false if was_mark => " ",
        false => &english[..english.len() - english.trim_start().len()],
    };
    let after = &english[english.trim_end().len()..];
    format!("{before}{said}{after}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Language; 4] = [
        Language::Spanish,
        Language::Spain,
        Language::Brazil,
        Language::Portugal,
    ];

    #[test]
    fn follows_the_phone() {
        for (tag, language) in [
            ("es-MX", Language::Spanish),
            ("es", Language::Spanish),
            ("es-ES", Language::Spain),
            ("pt-BR", Language::Brazil),
            ("pt", Language::Brazil),
            ("pt_PT", Language::Portugal),
            ("en-GB", Language::English),
            ("est", Language::English),
            ("", Language::English),
        ] {
            assert_eq!(Language::of(tag), language, "{tag}");
        }
    }

    #[test]
    fn names_what_is_on_the_screen() {
        let steps = "Tap Share, then Save Video.";
        assert_eq!(
            ALL.map(|language| language.say(steps)),
            [
                "Toca Compartir y luego Guardar video.",
                "Toca Compartir y luego Guardar vídeo.",
                "Toque em Compartilhar e depois em Salvar Vídeo.",
                "Toque em Partilhar e depois em Guardar vídeo.",
            ]
        );
        assert_eq!(
            Language::Portugal.say("Open the Files app, then Downloads."),
            "Abra a app Ficheiros e depois Descargas."
        );
        assert_eq!(Language::English.say(steps), steps);
    }

    #[test]
    fn keeps_numbers_and_leaves_titles_alone() {
        let es = Language::Spanish;
        assert_eq!(es.say("2 of 14 ready"), "2 de 14 listos");
        assert_eq!(es.say("Save 12 songs"), "Guardar 12 canciones");
        assert_eq!(
            es.say("Couldn’t read that link: Private video"),
            "No se pudo leer ese enlace: Private video"
        );
        assert_eq!(
            es.say("YouTube links need yt-dlp, which isn’t on this computer. Run “brew install yt-dlp” in a terminal, then start Pawket again."),
            "Los enlaces de YouTube necesitan yt-dlp, que no está en tu computadora. Ejecuta “brew install yt-dlp” en una terminal y vuelve a abrir Pawket."
        );
        // A title inside a sentence isn't changed, in Spain either.
        assert_eq!(
            Language::Spain.say("Try again: My video"),
            "Intentar de nuevo: My video"
        );
        for title in ["Snowy Nights", "42%", ""] {
            assert_eq!(es.say(title), title);
        }
    }

    #[test]
    fn every_line_is_whole_in_every_language() {
        for (index, (english, spanish, brazil)) in WORDS.iter().enumerate() {
            let count = english.matches(GAP).count();
            for words in [spanish, brazil] {
                assert!(!words.is_empty(), "{english}");
                // One long reason for a site not working is left out.
                assert_eq!(words.matches(GAP).count(), count, "{english}");
            }
            assert!(
                WORDS[..index].iter().all(|(words, ..)| words != english),
                "twice: {english}"
            );
        }
    }

    #[test]
    fn sentences_around_a_bold_word_stay_whole() {
        let line = [
            "Open the ",
            "Files",
            " app, then ",
            "Downloads",
            ", and tap ",
            "Pawket",
            ".",
        ];
        let said = |language| line.map(|part| piece(language, part)).concat();
        assert_eq!(
            said(Language::Spanish),
            "Abre la app Archivos, luego Descargas y toca Pawket."
        );
        assert_eq!(
            said(Language::Brazil),
            "Abra o app Arquivos, depois Downloads e toque em Pawket."
        );
        assert_eq!(
            said(Language::Portugal),
            "Abra a app Ficheiros, depois Descargas e toque em Pawket."
        );
        assert_eq!(said(Language::English), line.concat());
        assert_eq!(piece(Language::Spanish, "\n  "), "\n  ");
    }
}
