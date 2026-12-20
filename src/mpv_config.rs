//! Visual editor for the player's own mpv.conf (never rewrites standalone MPV).
//! Only known global options are applied. Unrelated lines/profiles are preserved.
use std::{collections::BTreeMap, fs, io::{self, Write}, path::{Path, PathBuf}};
use egui::{self, Ui};
use crate::core::MpvPlayer;

type Values = BTreeMap<String, String>;

fn choice_label(choice: &str) -> &str {
    match choice {
        "yes" => "Ligado",
        "no" => "Desligado",
        "auto" => "Automático",
        "auto-safe" => "Automático seguro",
        "auto-copy" => "Automático com cópia",
        "vaapi" => "VAAPI (Intel / AMD)",
        "nvdec" => "NVDEC (NVIDIA)",
        "vdpau" => "VDPAU",
        "vaapi-copy" => "VAAPI com cópia",
        "nvdec-copy" => "NVDEC com cópia",
        "vdpau-copy" => "VDPAU com cópia",
        _ => choice,
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Toggle,
    Choices(&'static [&'static str]),
}

struct OptionSpec {
    group: &'static str,
    key: &'static str,
    name: &'static str,
    help: &'static str,
    kind: Kind,
}

macro_rules! toggle {
    ($g:literal,$k:literal,$n:literal,$h:literal) => {
        OptionSpec { group:$g, key:$k, name:$n, help:$h, kind:Kind::Toggle }
    }
}
macro_rules! choices {
    ($g:literal,$k:literal,$n:literal,$h:literal,[$($v:literal),+]) => {
        OptionSpec { group:$g, key:$k, name:$n, help:$h, kind:Kind::Choices(&[$($v),+]) }
    }
}

const GROUPS: &[&str] = &["Vídeo", "Áudio", "Legendas", "Rede e cache", "Reprodução"];
static OPTIONS: &[OptionSpec] = &[
    choices!("Vídeo","hwdec","Decodificação por hardware","Usa a GPU para decodificar. Automático escolhe um método disponível.",["auto","auto-safe","auto-copy","vaapi","vaapi-copy","vdpau","vdpau-copy","nvdec","nvdec-copy","no"]),
    toggle!("Áudio","audio-pitch-correction","Preservar o tom da voz","Evita alterar o tom do áudio quando a velocidade muda."),
    toggle!("Áudio","audio-exclusive","Modo exclusivo","Pode impedir outros aplicativos de usar o dispositivo; depende do driver."),
    choices!("Áudio","audio-channels","Canais de áudio","Deixe em automático se não tiver um sistema surround.",["auto","auto-safe","stereo","5.1","7.1"]),
    choices!("Áudio","audio-samplerate","Taxa de amostragem (Hz)","0 deixa o MPV selecionar. O equalizador pode reamostrar separadamente.",["0","44100","48000","96000","192000"]),
    choices!("Áudio","audio-delay","Atraso do áudio (segundos)","Ajuste a sincronização entre som e imagem.",["-1","-0.5","-0.1","0","0.1","0.5","1"]),
    toggle!("Legendas","sub-visibility","Mostrar legendas","Liga ou desliga a exibição da faixa selecionada."),
    choices!("Legendas","sub-auto","Carregar legendas externas","Escolhe como localizar legendas próximas ao vídeo.",["no","exact","fuzzy","all"]),
    choices!("Legendas","sub-font-size","Tamanho das legendas","Ajusta o texto de legendas renderizadas pelo MPV.",["24","32","40","48","55","64","72"]),
    toggle!("Legendas","sub-bold","Legenda em negrito","Mais destaque em legendas de texto."),
    toggle!("Legendas","sub-italic","Legenda em itálico","Inclina legendas de texto."),
    choices!("Legendas","sub-border-size","Espessura do contorno","Melhora o contraste do texto.",["0","1","2","3","4","5"]),
    choices!("Legendas","sub-align-y","Posição vertical","Altera a posição de legendas de texto que permitem o ajuste.",["bottom","center","top"]),
    choices!("Legendas","sub-delay","Atraso da legenda (segundos)","Sincroniza o texto com a fala.",["-2","-1","-0.5","0","0.5","1","2"]),
    choices!("Rede e cache","cache","Cache de reprodução","Útil em redes instáveis; automático decide conforme a origem.",["auto","yes","no"]),
    toggle!("Rede e cache","cache-pause","Pausar para carregar","Aguarda dados quando o cache fica insuficiente."),
    choices!("Rede e cache","cache-pause-wait","Espera para retomar (s)","Quanto vídeo carregar antes de retomar após uma interrupção. Aumente se a rede oscilar.",["1","2","3","5","10"]),
    choices!("Rede e cache","network-timeout","Tempo limite de rede (s)","Limite para operações de rede compatíveis. Valores baixos podem interromper conexões lentas.",["10","20","30","60","120"]),
    toggle!("Rede e cache","cache-on-disk","Cache no disco","Armazena dados temporários no disco em vez de apenas na memória."),
    choices!("Rede e cache","cache-secs","Cache (segundos)","Limite de tempo desejado; também depende do limite de bytes.",["5","15","30","60","120","300"]),
    choices!("Rede e cache","demuxer-max-bytes","Limite de cache adiante","Valores maiores podem consumir mais memória.",["32MiB","64MiB","128MiB","256MiB","512MiB"]),
    choices!("Reprodução","hr-seek","Busca de posição precisa","Busca exata pode demorar mais para vídeos complexos.",["no","absolute","yes"]),
    choices!("Reprodução","screenshot-format","Formato da captura","Formato para novas capturas de tela.",["png","jpg","webp"]),
    toggle!("Reprodução","stop-screensaver","Impedir protetor de tela","Solicita que o sistema não durma durante reprodução; depende da integração."),
];

fn spec(key: &str) -> Option<&'static OptionSpec> {
    OPTIONS.iter().find(|option| option.key == key)
}
fn valid(key: &str, value: &str) -> bool {
    match spec(key).map(|s| s.kind) {
        Some(Kind::Toggle) => matches!(value, "yes" | "no"),
        Some(Kind::Choices(choices)) => choices.contains(&value),
        None => false,
    }
}

// This deliberately recognizes only simple global options. Profiles, includes,
// unknown options and exotic quoting are not executed by this frontend.
fn section(line: &str) -> Option<bool> {
    let t = line.trim();
    if t.starts_with('[') {
        let name = t.split_once(']')?.0.strip_prefix('[')?.trim();
        return Some(name == "default");
    }
    None
}
fn split_comment(line: &str) -> (&str, Option<&str>) {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        if c == '\'' || c == '"' {
            if quote == Some(c) { quote = None; }
            else if quote.is_none() { quote = Some(c); }
        } else if c == '#' && quote.is_none() {
            return (&line[..i], Some(&line[i..]));
        }
    }
    (line, None)
}
fn parse_line(line: &str) -> Option<(&str, String)> {
    let (code, _) = split_comment(line.trim());
    let code = code.trim();
    if code.is_empty() { return None; }
    let (key, value) = match code.split_once('=') {
        Some((key, value)) => (key.trim(), value.trim()),
        None => match code.strip_prefix("no-") {
            Some(key) => (key, "no"),
            None => (code, "yes"),
        },
    };
    let key = key.strip_prefix("--").unwrap_or(key);
    spec(key)?;
    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(value);
    Some((key, value.to_owned()))
}
fn parse(text: &str) -> Values {
    let mut global = true;
    let mut result = Values::new();
    for line in text.lines() {
        if let Some(is_global) = section(line) { global = is_global; continue; }
        if global {
            if let Some((key, value)) = parse_line(line) { result.insert(key.to_owned(), value); }
        }
    }
    result
}

fn config_path() -> io::Result<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("linux-media-player/mpv.conf"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Pasta de configuração não encontrada"))
}
fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}
pub(crate) fn load_overrides() -> io::Result<Values> {
    Ok(parse(&read_optional(&config_path()?)?.unwrap_or_default()).into_iter()
        .filter(|(key, value)| valid(key, value) && !crate::video_policy::manages(key)).collect())
}

fn update_text(text: &str, before: &Values, after: &Values) -> String {
    let changed = |key: &str| before.get(key) != after.get(key);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = String::new();
    // Put explicit overrides first, in the global section. Remove superseded
    // entries in all global sections, but never alter profile-local options.
    for (key, value) in after {
        if changed(key) && valid(key, value) {
            result.push_str(&format!("{key}={value}{newline}"));
        }
    }
    let mut global = true;
    for line in text.split_inclusive('\n') {
        if let Some(is_global) = section(line) { global = is_global; }
        if global {
            if let Some((key, _)) = parse_line(line) {
                if changed(key) {
                    if let Some(comment) = split_comment(line.trim_end_matches(['\r','\n'])).1 {
                        result.push_str(comment);
                        result.push_str(newline);
                    }
                    continue;
                }
            }
        }
        result.push_str(line);
    }
    result
}
fn create_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
fn save_document(path: &Path, expected: &Option<String>, updated: &str) -> io::Result<()> {
    if read_optional(path)? != *expected {
        return Err(io::Error::new(io::ErrorKind::Other, "O arquivo mudou fora do app. Recarregue antes de salvar."));
    }
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if !metadata.file_type().is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "O arquivo de configuração não é um arquivo regular."));
        }
    }
    let parent = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput,"Pasta inválida"))?;
    fs::create_dir_all(parent)?;
    let nonce = rand::random::<u64>();
    let temp = parent.join(format!(".mpv-{nonce:016x}.tmp"));
    let backup = parent.join(format!("mpv.conf.{nonce:016x}.bak"));
    let result = (|| {
        create_file(&temp, updated.as_bytes())?;
        if let Some(old) = expected { create_file(&backup, old.as_bytes())?; }
        fs::rename(&temp,path)
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}

/// Change only the global hwdec option, preserving comments, unrelated
/// settings and profiles. Persist in the same file used by the visual editor.
fn set_hwdec_at(path: &Path, mode: &str, previous: &str,
    mut apply: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    if !valid("hwdec", mode) { return Err("Decodificador inválido".into()); }
    let original = read_optional(path).map_err(|e| e.to_string())?;
    let initial = original.as_deref().unwrap_or("# Opções avançadas do K Player\n");
    let before = parse(initial);
    let mut after = before.clone();
    after.insert("hwdec".into(), mode.into());
    let updated = update_text(initial, &before, &after);

    // MPV accepts this property at runtime. Never save a rejected choice.
    apply(mode)?;
    if original.as_deref() != Some(updated.as_str()) {
        if let Err(err) = save_document(path, &original, &updated) {
            let rollback = apply(previous);
            return Err(match rollback {
                Ok(()) => format!("Não foi possível salvar: {err}. Modo anterior restaurado."),
                Err(rollback) => format!("Não foi possível salvar: {err}. Falha ao restaurar: {rollback}"),
            });
        }
    }
    Ok(())
}

pub(crate) fn select_hwdec(mpv: &MpvPlayer, mode: &str) -> Result<(), String> {
    let path = config_path().map_err(|e| e.to_string())?;
    let previous = mpv.config_value("hwdec").ok_or("MPV não retornou o decodificador atual")?;
    set_hwdec_at(&path, mode, &previous, |value| mpv.apply_config_value("hwdec", value))?;
    tracing::info!("Manual decoder selected: {mode}");
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Editor {
    path: PathBuf,
    original: Option<String>,
    saved: Values,
    draft: Values,
    current: BTreeMap<String, Option<String>>,
    group: String,
    search: String,
    status: String,
    error: bool,
}
impl Editor {
    pub fn open(mpv: &MpvPlayer) -> io::Result<Self> {
        let path = config_path()?;
        let original = read_optional(&path)?;
        let saved = parse(original.as_deref().unwrap_or_default());
        let current = OPTIONS.iter().map(|o| (o.key.to_owned(), mpv.config_value(o.key))).collect();
        Ok(Self { path, original, draft:saved.clone(), saved, current, group:GROUPS[0].to_owned(),
            search:String::new(), status:String::new(), error:false })
    }

    fn save(&mut self, mpv: &MpvPlayer) -> io::Result<()> {
        let initial = self.original.as_deref().unwrap_or("# Opções avançadas do K Player\n");
        let updated = update_text(initial, &self.saved, &self.draft);
        save_document(&self.path, &self.original, &updated)?;
        let mut accepted = 0;
        let mut restart = Vec::new();
        for option in OPTIONS {
            if self.saved.get(option.key) == self.draft.get(option.key) { continue; }
            match self.draft.get(option.key) {
                Some(value) if valid(option.key, value) => {
                    match mpv.apply_config_value(option.key, value) {
                        Ok(()) => accepted += 1,
                        Err(err) => restart.push(format!("{} ({err})", option.name)),
                    }
                }
                _ => restart.push(format!("{} (restaurar padrão)", option.name)),
            }
            self.current.insert(option.key.to_owned(), mpv.config_value(option.key));
        }
        self.original = Some(updated);
        self.saved = self.draft.clone();
        self.error = false;
        self.status = format!("Arquivo salvo. {accepted} ajuste(s) aceito(s) nesta sessão.");
        if !restart.is_empty() {
            self.status.push_str(&format!("\nReinicie o player para tentar aplicar: {}", restart.join("; ")));
        } else {
            self.status.push_str("\nAlgumas opções só surtem efeito ao reabrir a mídia.");
        }
        Ok(())
    }

    fn import_standalone(&mut self) -> io::Result<()> {
        let path = dirs::config_dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound,"Pasta de configuração não encontrada"))?.join("mpv/mpv.conf");
        let imported = parse(&fs::read_to_string(path)?);
        let mut count = 0;
        for (key, value) in imported {
            if valid(&key, &value) {
                self.draft.insert(key, value);
                count += 1;
            }
        }
        self.error = false;
        self.status = format!("{count} opção(ões) reconhecida(s) importada(s). Revise e clique em Salvar. O MPV original não será alterado.");
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui, mpv: &MpvPlayer) -> bool {
        ui.label("Escolha uma categoria e ajuste somente o que precisar.");
        ui.horizontal_wrapped(|ui| {
            for group in GROUPS {
                ui.selectable_value(&mut self.group, (*group).to_owned(), *group)
                    .on_hover_text(format!("Mostrar opções de {group}."));
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.search)
            .hint_text("Buscar configuração").desired_width(f32::INFINITY))
            .on_hover_text("Buscar pelo nome, comando ou descrição.");
        ui.separator();
        let query = self.search.trim().to_lowercase();
        let mut visible = 0;
        let height = (ui.ctx().screen_rect().height() - 205.0).clamp(85.0, 350.0);
        egui::ScrollArea::vertical().id_salt("mpv-options-scroll").max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for option in OPTIONS {
                if (query.is_empty() && option.group != self.group)
                    || (!query.is_empty() && !format!("{} {} {} {}",option.name,option.key,option.group,option.help).to_lowercase().contains(&query)) { continue; }
                visible += 1;
                ui.push_id(option.key, |ui| {
                    let mut value = self.draft.get(option.key).cloned();
                    let active = self.current.get(option.key).and_then(|v| v.as_deref()).unwrap_or("indisponível");
                    let tip = format!("{}\nComando: {}\nNesta sessão: {}", option.help, option.key, active);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_sized([220.0, 28.0], egui::Label::new(option.name)).on_hover_text(&tip);
                        let label = value.as_deref().map(choice_label).unwrap_or("Padrão");
                        egui::ComboBox::from_id_salt("value")
                            .width(180.0).selected_text(label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut value, None, "Padrão").on_hover_text("Usar a configuração normal do K Player.");
                                let choices: &[&str] = match option.kind {
                                    Kind::Toggle => &["yes", "no"],
                                    Kind::Choices(choices) => choices,
                                };
                                for &choice in choices {
                                    if option.key=="hwdec" && choice=="no" && crate::gpu_guard::strict() {continue;}
                                    ui.selectable_value(&mut value, Some(choice.to_owned()), choice_label(choice)).on_hover_text(&tip);
                                }
                            }).response.on_hover_text(&tip);
                    });
                    if let Some(ref value) = value {
                        if !valid(option.key,value) {
                            ui.small(format!("Valor externo preservado: {value}"));
                        }
                    }
                    if let Some(value) = value { self.draft.insert(option.key.to_owned(),value); }
                    else { self.draft.remove(option.key); }
                    ui.separator();
                });
            }
            if visible == 0 { ui.label("Nenhuma opção encontrada."); }
        });
        ui.horizontal_wrapped(|ui| {
            ui.menu_button("Gerenciar arquivo", |ui| {
                if ui.button("Importar do MPV").on_hover_text("Importar opções reconhecidas sem modificar o MPV original.").clicked() {
                    if let Err(err) = self.import_standalone() { self.status = err.to_string(); self.error = true; }
                    ui.close_menu();
                }
                if ui.button("Recarregar").on_hover_text("Descartar alterações não salvas e reler o arquivo.").clicked() {
                    match Self::open(mpv) { Ok(editor) => *self = editor, Err(err) => { self.status=err.to_string(); self.error=true; } }
                    ui.close_menu();
                }
                if ui.button("Restaurar padrões").on_hover_text("Preparar a remoção dos ajustes explícitos após salvar.").clicked() {
                    self.draft.clear();
                    self.status = "Salve para confirmar a restauração.".to_owned();
                    self.error = false;
                    ui.close_menu();
                }
            });
            ui.label("Sobre o arquivo").on_hover_text(format!("{}\nOpções externas e perfis são preservados. O Modo Filme controla HDR para SDR.", self.path.display()));
        });
        if !self.status.is_empty() {
            if self.error { ui.colored_label(egui::Color32::LIGHT_RED, &self.status); }
            else { ui.label(&self.status); }
        }
        let mut close = false;
        ui.horizontal(|ui| {
            if ui.add_enabled(self.saved != self.draft,egui::Button::new("Salvar e aplicar")).on_hover_text("Salvar o mpv.conf local e tentar aplicar as opções durante a reprodução.").clicked() {
                if let Err(err)=self.save(mpv) { self.status=format!("Não foi possível salvar: {err}"); self.error=true; }
            }
            if ui.button(if self.saved == self.draft { "Fechar" } else { "Cancelar alterações" }).on_hover_text("Fechar sem salvar mudanças pendentes.").clicked() { close = true; }
        });
        close
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flags_choices_and_sections() {
        let v = parse("# comment\nhwdec=auto\naudio-pitch-correction\nno-sub-visibility\n[custom]\nhwdec=no\n[default]\ncache='yes' # note\n");
        assert_eq!(v["hwdec"],"auto");
        assert_eq!(v["audio-pitch-correction"],"yes");
        assert_eq!(v["sub-visibility"],"no");
        assert_eq!(v["cache"],"yes");
        assert!(!valid("vo","gpu-next"));
        assert!(!valid("scale","lanczos"));
        assert!(!valid("interpolation","yes"));
        assert!(!valid("load-scripts","yes"));
        assert!(!valid("hwdec","not-valid"));
    }
    #[test]
    fn update_retains_profiles_comments_unknown_and_unchanged_values() {
        let text="# keep\nhwdec=no # keep too\nvo=gpu-next\ncache=yes\n[cinema]\nhwdec=nvdec\n[default]\nhwdec=auto\n";
        let before=parse(text);
        let mut after=before.clone();
        after.insert("hwdec".into(),"vaapi".into());
        after.remove("cache");
        let out=update_text(text,&before,&after);
        assert!(out.contains("# keep\n"));
        assert!(out.contains("# keep too\n"));
        assert!(out.contains("vo=gpu-next\n"));
        assert!(out.contains("[cinema]\nhwdec=nvdec\n"));
        assert_eq!(parse(&out),after);
        assert!(!out.contains("cache=yes"));
    }
    #[test]
    fn atomic_save_checks_external_changes_and_keeps_backup() {
        let dir=std::env::temp_dir().join(format!("lmp-mpv-conf-{:016x}",rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path=dir.join("mpv.conf");
        save_document(&path,&None,"hwdec=auto\n").unwrap();
        let expected=read_optional(&path).unwrap();
        save_document(&path,&expected,"hwdec=no\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(),"hwdec=no\n");
        assert!(save_document(&path,&expected,"hwdec=vaapi\n").is_err());
        let backup=fs::read_dir(&dir).unwrap().flatten().find(|e| e.path().extension().is_some_and(|s|s=="bak")).unwrap();
        assert_eq!(fs::read_to_string(backup.path()).unwrap(),"hwdec=auto\n");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn manual_selection_preserves_global_options_and_profiles() {
        let dir = std::env::temp_dir().join(format!("lmp-hwdec-{:016x}",rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("mpv.conf");
        let original = "# comment\nhwdec=auto\ncache=yes\n[cinema]\nhwdec=nvdec\n";
        fs::write(&path, original).unwrap();
        let mut calls = Vec::new();
        set_hwdec_at(&path, "no", "auto", |v| { calls.push(v.to_owned()); Ok(()) }).unwrap();
        assert_eq!(calls, vec!["no"]);
        let selected = fs::read_to_string(&path).unwrap();
        assert_eq!(parse(&selected)["hwdec"], "no");
        assert_eq!(parse(&selected)["cache"], "yes");
        assert!(selected.contains("[cinema]\nhwdec=nvdec\n"));
        assert!(selected.contains("# comment"));
        assert!(set_hwdec_at(&path, "invalid", "no", |_| panic!("invalid choice applied")).is_err());
        assert!(set_hwdec_at(&path, "vaapi", "no", |_| Err("rejected".into())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), selected);
        let mut calls = Vec::new();
        let result = set_hwdec_at(&path, "auto-safe", "no", |v| {
            calls.push(v.to_owned());
            if v == "auto-safe" { fs::write(&path, "# externally changed\nhwdec=no\n").unwrap(); }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(calls, vec!["auto-safe", "no"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "# externally changed\nhwdec=no\n");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn catalog_keys_unique_and_values_safe() {
        let mut keys=std::collections::HashSet::new();
        for option in OPTIONS {
            assert!(keys.insert(option.key));
            assert!(GROUPS.contains(&option.group));
            assert!(!option.key.contains(['\n','=',' ']));
            if let Kind::Choices(choices)=option.kind {
                for value in choices { assert!(!value.contains(['\n','#','\r'])); assert!(valid(option.key,value)); }
            }
        }
    }
}
