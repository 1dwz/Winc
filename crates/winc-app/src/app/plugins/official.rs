//! 官方语言插件：用到某种语言的语言服务器或调试适配器时，自动从市场安装该语言的插件，之后与
//! 其他插件一样更新和移除。没有开启的官方插件只提供语言服务器和调试适配器，插件模块关闭时也是
//! 如此。

use std::cell::RefCell;
use std::time::SystemTime;

use super::*;
use winc_config::PluginSource;

/// 官方插件所服务的模块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ToolModule {
    Lsp,
    Debug,
}

/// 官方插件提供的一种调试适配器。
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct OfficialDebugger {
    /// 适配器的类型。
    pub(in crate::app) name: &'static str,
    /// 适用的语言。
    pub(in crate::app) languages: &'static [&'static str],
    /// 是否调试编译好的程序，不能直接调试源文件。
    pub(in crate::app) native: bool,
}

/// 市场中的一个官方语言插件。
struct Official {
    id: &'static str,
    /// 提供语言服务器的语言。
    languages: &'static [&'static str],
    debugger: Option<OfficialDebugger>,
}

const fn debugger(
    name: &'static str,
    languages: &'static [&'static str],
    native: bool,
) -> Option<OfficialDebugger> {
    Some(OfficialDebugger {
        name,
        languages,
        native,
    })
}

const fn official(
    id: &'static str,
    languages: &'static [&'static str],
    debugger: Option<OfficialDebugger>,
) -> Official {
    Official {
        id,
        languages,
        debugger,
    }
}

/// 设置页按此顺序列出各插件的语言和调试适配器。
const OFFICIAL: [Official; 8] = [
    official(
        "winc.python",
        &["python"],
        debugger("python", &["python"], false),
    ),
    official("winc.go", &["go"], debugger("go", &["go"], false)),
    official(
        "winc.javascript",
        &["javascript", "typescript", "tsx", "vue"],
        debugger("node", &["javascript", "typescript"], false),
    ),
    official(
        "winc.c-cpp",
        &["c", "cpp"],
        debugger("lldb", &["c", "cpp"], true),
    ),
    official("winc.rust", &["rust"], debugger("lldb", &["rust"], true)),
    official("winc.lua", &["lua"], None),
    official("winc.latex", &["latex"], None),
    official("winc.qml", &["qml"], None),
];

/// 官方仓库的地址与所有者、仓库的数字标识。
const REPOSITORY: &str = "https://github.com/DEEIX-AI/winc-plugins";
const IDENTITY: (u64, u64) = (282_221_413, 1_486_748_215);

/// 官方插件的清单要求的 Winc 版本，支持它们的程序的版本号可能较低。
pub(super) const WINC: &str = "0.4.0";

/// 安装失败后再次用到时，至少相隔多久才重试。
const RETRY: Duration = Duration::from_secs(60);

impl Official {
    /// 清单 `plugin` 是否提供本插件应有的全部语言服务器和调试适配器。
    fn served_by(&self, plugin: &Plugin) -> bool {
        let mut servers = plugin.language_servers.iter();
        let debugger = |wanted: OfficialDebugger| {
            (plugin.debuggers.iter())
                .filter_map(|tool| tool.debugger.as_ref())
                .any(|debugger| debugger.name == wanted.name)
        };
        (self.languages.iter())
            .all(|language| servers.clone().any(|tool| tool.language == *language))
            && servers.all(|tool| tool.server.is_some())
            && self.debugger.is_none_or(debugger)
    }

    /// 本插件的调试适配器是否适用于语言 `language`。
    fn debugs(&self, language: &str) -> bool {
        (self.debugger).is_some_and(|debugger| debugger.languages.contains(&language))
    }
}

/// 返回官方插件的各种调试适配器，同类型的在不同插件中各有一项。
pub(in crate::app) fn official_debuggers() -> impl Iterator<Item = OfficialDebugger> {
    OFFICIAL.iter().filter_map(|official| official.debugger)
}

/// 返回官方插件的调试适配器的类型，不重复。
pub(crate) fn official_debugger_types() -> Vec<&'static str> {
    let mut names: Vec<_> = official_debuggers().map(|debugger| debugger.name).collect();
    names.dedup();
    names
}

/// 返回官方插件中调试编译好的程序的适配器的类型，没有时为空。
pub(crate) fn native_debugger() -> &'static str {
    (official_debuggers().find(|debugger| debugger.native)).map_or("", |debugger| debugger.name)
}

/// 官方插件是否提供语言 `language` 的语言服务器，不论是否已安装。
pub(in crate::app) fn has_official_server(language: &str) -> bool {
    (OFFICIAL.iter()).any(|official| official.languages.contains(&language))
}

fn by_id(id: &str) -> Option<&'static Official> {
    OFFICIAL.iter().find(|official| official.id == id)
}

/// 标识 `id` 是否为官方语言插件。
pub(super) fn is_official(id: &str) -> bool {
    by_id(id).is_some()
}

/// 状态为 `status` 的插件 `installed` 是否只提供语言服务器和调试适配器。
pub(super) fn tools_only(
    installed: &InstalledPlugin,
    status: PluginStatus,
    config: &Config,
    state: &State,
) -> bool {
    let off = match status {
        PluginStatus::On => config.plugins_enabled != Some(true),
        PluginStatus::Off | PluginStatus::ProjectOff | PluginStatus::ProjectPending => true,
        _ => false,
    };
    let modules = config.lsp_enabled == Some(true) || config.debug_enabled == Some(true);
    off && modules && provides(installed, state)
}

/// 插件 `installed` 是否为来自官方仓库的官方插件，不包括开发插件。
pub(super) fn provides(installed: &InstalledPlugin, state: &State) -> bool {
    !installed.development
        && (installed.manifest.as_ref()).is_ok_and(|plugin| {
            is_official(&plugin.id) && state.plugin_source(&plugin.id).is_some_and(is_ours)
        })
}

/// 来源 `from` 是否为官方仓库，包括改名之后。
fn is_ours(from: &PluginSource) -> bool {
    let identity = from.registry.as_ref().and_then(|record| record.identity);
    from.same_repository(REPOSITORY) || identity == Some(IDENTITY)
}

/// 读取插件目录的范围。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CatalogScope {
    /// 登记的开发插件，插件模块关闭时为空。
    pub(crate) dev: Vec<PathBuf>,
    /// 插件模块开启，读取全部插件。关闭时只读取官方插件。
    all: bool,
}

impl CatalogScope {
    /// 返回读取全部插件和开发插件 `dev` 的范围。
    #[cfg(test)]
    pub(super) fn everything(dev: &[PathBuf]) -> Self {
        Self {
            dev: dev.to_vec(),
            all: true,
        }
    }

    /// 是否读取插件文件夹 `folder`。
    pub(super) fn reads(&self, folder: &Path) -> bool {
        self.all || read_manifest(folder).is_ok_and(|plugin| is_official(&plugin.id))
    }
}

/// 官方插件的安装进度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    /// 正在后台检查、下载和写入。
    Installing,
    /// 已写入，等待读取序号不小于此值的插件清单。
    Written(u64),
    /// 已装好或不需要安装。
    Settled,
    /// 在此时刻安装失败。
    Failed(Instant),
}

/// 本次运行中需要过的官方插件，各窗口共用。
#[derive(Debug, Default)]
pub(crate) struct OfficialInstalls(RefCell<BTreeMap<&'static str, Progress>>);

/// 后台安装一个官方插件的结果，已装好或不需要安装时为 `None`。
pub(crate) type OfficialOutcome = Result<Option<Box<PluginOperation>>, String>;

impl OfficialInstalls {
    /// 记录插件 `id` 已写入，`seq` 为包含它的插件清单的读取序号，没有写入时为 `None`。
    pub(crate) fn finish(&self, id: &'static str, seq: Option<u64>) {
        let progress = seq.map_or(Progress::Settled, Progress::Written);
        self.0.borrow_mut().insert(id, progress);
    }

    /// 记录插件 `id` 安装失败。
    pub(crate) fn fail(&self, id: &'static str) {
        let failed = Progress::Failed(Instant::now());
        self.0.borrow_mut().insert(id, failed);
    }

    /// 序号为 `seq` 的插件清单已读出。
    pub(crate) fn loaded(&self, seq: u64) {
        for progress in self.0.borrow_mut().values_mut() {
            if matches!(progress, Progress::Written(needed) if *needed <= seq) {
                *progress = Progress::Settled;
            }
        }
    }

    /// 清除已结束的记录，再次需要时重新检查。
    fn forget_settled(&self) {
        self.0.borrow_mut().retain(|_, progress| progress.pending());
    }

    fn pending(&self, id: &str) -> bool {
        (self.0.borrow().get(id)).is_some_and(|progress| progress.pending())
    }

    /// 登记插件 `id` 开始安装，返回失败时是否提示用户。本次运行已登记过时返回 `None`，但失败后
    /// 用户主动要求（`asked`）或已过 [`RETRY`] 时重试，自动重试的失败不再提示。
    fn begin(&self, id: &'static str, asked: bool) -> Option<bool> {
        let mut installs = self.0.borrow_mut();
        let notify = match installs.get(id) {
            None => true,
            Some(Progress::Failed(at)) if asked || at.elapsed() >= RETRY => asked,
            Some(_) => return None,
        };
        installs.insert(id, Progress::Installing);
        Some(notify)
    }
}

impl Progress {
    fn pending(self) -> bool {
        matches!(self, Self::Installing | Self::Written(_))
    }
}

/// 一个要检查的官方插件。
struct Wanted {
    official: &'static Official,
    /// 没有安装时是否安装。
    missing: bool,
    /// 已安装的版本是否可以替换。
    replace: bool,
    /// 失败时是否提示用户。
    notify: bool,
}

impl Wanted {
    /// 返回是否需要安装插件目录 `root` 中没有或缺少工具的插件，值为已安装的版本。
    fn check(&self, root: &Path) -> Result<Option<Option<String>>, String> {
        let current = match read_manifest(&root.join(self.official.id)) {
            Ok(plugin) if plugin.id == self.official.id => Some(plugin),
            _ => match install::installed(root, self.official.id)? {
                Some((folder, _)) => Some(read_manifest(&folder)?),
                None => None,
            },
        };
        Ok(match current {
            None => self.missing.then_some(None),
            Some(plugin) if self.official.served_by(&plugin) => None,
            Some(plugin) => self.replace.then_some(Some(plugin.version)),
        })
    }
}

/// 从市场下载并安装各官方插件，已安装时（版本在第二项中）只安装更高的版本，逐个以 `done` 报告
/// 结果。
fn install_from_market(
    root: &Path,
    wanted: Vec<(&'static Official, Option<String>)>,
    done: impl Fn(&'static str, Result<PluginOperation, String>),
) {
    if wanted.is_empty() {
        return;
    }
    let index = match registry::fetch() {
        Ok(index) => index,
        Err(error) => {
            for (official, _) in wanted {
                done(official.id, Err(error.message()));
            }
            return;
        }
    };
    let mut found = Vec::new();
    for (official, version) in wanted {
        let newer = |entry: &&registry::Entry| {
            version.as_ref().is_none_or(|version| {
                winc_config::compare_versions(&entry.version, version).is_gt()
            })
        };
        match index.entry(official.id).filter(newer) {
            Some(entry) => found.push((official, entry)),
            None => done(
                official.id,
                Err(t!("official-plugin-no-version").to_owned()),
            ),
        }
    }
    // 各插件都在官方仓库中，同一提交只下载一次。
    found.sort_by_key(|(_, entry)| &entry.commit);
    for group in found.chunk_by(|a, b| a.1.commit == b.1.commit) {
        let archive = registry::download(group[0].1);
        for (official, entry) in group {
            let bytes = archive.as_ref().map_err(Clone::clone);
            done(
                official.id,
                bytes.and_then(|bytes| install_entry(root, official, entry, bytes)),
            );
        }
    }
}

/// 安装归档 `bytes` 中的插件 `entry`。
///
/// # Errors
///
/// 归档与市场索引不符、插件不支持当前的 Winc 或缺少应有的工具，或无法写入时返回说明。
fn install_entry(
    root: &Path,
    official: &Official,
    entry: &registry::Entry,
    bytes: &[u8],
) -> Result<PluginOperation, String> {
    let prepared = registry::prepare(entry, root, bytes, &Cancel::default())?;
    let plugin = read_manifest(&prepared.source)?;
    if !plugin.compatible || !official.served_by(&plugin) {
        return Err(t!("official-plugin-no-version").to_owned());
    }
    install::install(prepared)
}

impl PluginCatalog {
    #[cfg(test)]
    pub(crate) fn load(folder: PathBuf, dev: &[PathBuf], active: impl Fn() -> bool) -> Self {
        Self::load_scope(folder, &CatalogScope::everything(dev), active)
    }

    /// 返回只含已安装的官方插件的清单，不重新读取磁盘。
    fn keeping_official(&self) -> Self {
        let mut kept = self.relocalize(self.locale);
        kept.plugins.retain(|plugin| {
            let id = plugin
                .manifest
                .as_ref()
                .map(|manifest| manifest.id.as_str());
            !plugin.development && id.is_ok_and(is_official)
        });
        kept
    }

    /// 返回标识为 `id` 的开发插件所在的目录。
    #[cfg(test)]
    pub(crate) fn development_folder(&self, id: &str) -> Option<&Path> {
        let plugin = (self.plugins.iter()).find(|plugin| {
            plugin.development && plugin.manifest.as_ref().is_ok_and(|m| m.id == id)
        })?;
        Some(plugin.folder.as_path())
    }
}

impl App {
    /// 是否需要读取插件：插件模块开启，或语言服务器、调试模块开启而要使用官方插件。
    pub(crate) fn plugins_wanted(&self) -> bool {
        self.plugins_enabled() || self.lsp_enabled() || self.debug_enabled()
    }

    /// 返回要读取的插件，不需要读取时为 `None`。
    pub(crate) fn catalog_scope(&self) -> Option<CatalogScope> {
        let all = self.plugins_enabled();
        self.plugins_wanted().then(|| CatalogScope {
            dev: match all {
                true => self.development_plugins().to_vec(),
                false => Vec::new(),
            },
            all,
        })
    }

    /// 用到语言 `language`：为已开启的语言服务器和调试模块在后台装好它的官方插件，已装好时不做
    /// 任何事。
    pub(in crate::app) fn need_official_language(&self, language: &str) {
        let (lsp, debug) = (self.lsp_enabled(), self.debug_enabled());
        self.need_official(false, |official| {
            lsp && official.languages.contains(&language) || debug && official.debugs(language)
        });
    }

    /// 当前文档改变或开启了模块：装好当前文档的语言的官方插件，见
    /// [`App::need_official_language`]。
    pub(in crate::app) fn need_official_active(&self) {
        if let Some(doc) = self.editor.active() {
            self.need_official_language(doc.highlighter.language().id);
        }
    }

    /// 设置中指定了类型为 `kind` 的调试适配器的程序：后台装好提供它的官方插件。
    pub(in crate::app) fn need_official_debugger(&self, kind: &str) {
        if self.debug_enabled() {
            self.need_official(true, |official| {
                official
                    .debugger
                    .is_some_and(|debugger| debugger.name == kind)
            });
        }
    }

    /// 用户要使用符合 `serves` 而尚未安装的调试适配器：后台安装官方插件，返回是否要等待。`waited`
    /// 表示已经等过，这时不再重试。
    pub(in crate::app) fn await_official_debugger(
        &mut self,
        serves: impl Fn(OfficialDebugger) -> bool,
        waited: bool,
    ) -> bool {
        let serves = |official: &Official| official.debugger.is_some_and(&serves);
        if !waited {
            self.need_official(true, serves);
        }
        let pending = self.official_pending(serves);
        if pending && !waited {
            self.notify(
                NoticeKind::Info,
                t!("official-plugin-installing").to_owned(),
            );
        }
        pending
    }

    /// 返回适用于语言 `language` 的官方适配器的类型，提供它的插件被用户移除时 `removed` 为真。
    pub(in crate::app) fn official_debugger_for(
        &self,
        language: &str,
        removed: bool,
    ) -> Option<&'static str> {
        let mut found = (OFFICIAL.iter()).filter(|official| {
            official.debugs(language) && self.official_removed(official.id) == removed
        });
        Some(found.next()?.debugger?.name)
    }

    /// 提供语言 `language` 的语言服务器的官方插件是否仍在安装或读取。
    pub(in crate::app) fn official_pending_language(&self, language: &str) -> bool {
        self.lsp_enabled()
            && self.official_pending(|official| official.languages.contains(&language))
    }

    /// 用户是否移除了官方插件 `id`。移除后只在重新开启模块或添加语言时再安装。
    pub(in crate::app) fn official_removed(&self, id: &str) -> bool {
        let catalog = self.plugins.as_ref().and_then(|p| p.catalog.as_ref());
        self.config.plugins_active.get(id) == Some(&false)
            && catalog.is_some_and(|catalog| {
                !(catalog.plugins.iter())
                    .any(|plugin| plugin.manifest.as_ref().is_ok_and(|m| m.id == id))
            })
    }

    fn official_pending(&self, serves: impl Fn(&Official) -> bool) -> bool {
        let reading = self.link.proxy.is_some()
            && (self.plugins.as_ref()).is_none_or(|plugins| plugins.catalog.is_none());
        OFFICIAL
            .iter()
            .filter(|official| serves(official))
            .any(|official| reading || self.link.shared.official.pending(official.id))
    }

    /// 后台检查并安装符合 `serves` 的官方插件，`asked` 表示由用户的操作直接引起。没有事件循环
    /// （测试中）时不安装。
    fn need_official(&self, asked: bool, serves: impl Fn(&Official) -> bool) {
        let (Some(proxy), Some(root)) = (&self.link.proxy, winc_config::plugins_dir()) else {
            return;
        };
        let wanted: Vec<_> = (OFFICIAL.iter())
            .filter(|official| serves(official))
            .filter_map(|official| {
                Some(Wanted {
                    notify: self.link.shared.official.begin(official.id, asked)?,
                    // 用户移除的插件记为关闭，不再自动安装。
                    missing: self.config.plugins_active.get(official.id) != Some(&false),
                    replace: self.state.plugin_source(official.id).is_some_and(is_ours),
                    official,
                })
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let proxy = proxy.clone();
        winc_editor::background::spawn_blocking(move || {
            let send = |id, outcome: OfficialOutcome| {
                let notify = (wanted.iter()).any(|one| one.official.id == id && one.notify);
                let _ = proxy.send_event(UserEvent::OfficialPlugin(id, outcome, notify));
            };
            let mut install = Vec::new();
            for one in &wanted {
                match one.check(&root) {
                    Ok(Some(version)) => install.push((one.official, version)),
                    Ok(None) => send(one.official.id, Ok(None)),
                    Err(problem) => send(one.official.id, Err(problem)),
                }
            }
            install_from_market(&root, install, |id, result| {
                send(id, result.map(|done| Some(Box::new(done))));
            });
        });
    }

    /// 插件模块关闭时没有更新提示，每天从市场更新一次正在使用的官方插件。
    pub(super) fn update_official_plugins(&mut self) {
        let now = updates::epoch_seconds(SystemTime::now());
        if self.plugins_enabled()
            || self.config.plugins_check_updates == Some(false)
            || !updates::check_due(
                self.state.plugin_updates_checked(),
                now,
                updates::CHECK_INTERVAL,
            )
        {
            return;
        }
        let (Some(proxy), Some(root)) = (self.link.proxy.clone(), winc_config::plugins_dir())
        else {
            return;
        };
        let catalog = self.plugins.as_ref().and_then(|p| p.catalog.as_ref());
        let installed: Vec<_> = (catalog.into_iter())
            .flat_map(|catalog| &catalog.plugins)
            .filter(|plugin| provides(plugin, &self.state))
            .filter_map(|plugin| {
                let plugin = plugin.manifest.as_ref().ok()?;
                Some((by_id(&plugin.id)?, Some(plugin.version.clone())))
            })
            .collect();
        if installed.is_empty() {
            return;
        }
        self.update_state(move |state| {
            state.claim_plugin_update_check(now, 0);
        });
        winc_editor::background::spawn_blocking(move || {
            install_from_market(&root, installed, |id, result| {
                if let Ok(done) = result {
                    let outcome = Ok(Some(Box::new(done)));
                    let _ = proxy.send_event(UserEvent::OfficialPlugin(id, outcome, false));
                }
            });
        });
    }

    /// 记下自动安装的官方插件 `installed` 的来源，并批准它声明的权限。
    ///
    /// 没有开启的官方插件只提供语言服务器和调试适配器，开启对应模块即已同意使用。
    pub(crate) fn official_plugin_installed(&mut self, installed: PluginOperation) {
        let PluginOperation::Installed {
            id,
            version,
            permissions,
            source: Some(source),
            ..
        } = installed
        else {
            return;
        };
        self.forget_plugin_update(&id);
        self.update_state(move |state| {
            state.approve_plugin(&id, &version, &permissions);
            state.record_plugin_source(&id, source);
        });
        self.link
            .shared
            .request(crate::winc::Request::PluginGrantsChanged(self.link.key));
    }

    /// 说明官方插件 `id` 没有装好的原因。
    pub(crate) fn official_plugin_failed(&mut self, id: &str, reason: &str) {
        let message = t!("official-plugin-failed", name = id, reason = reason);
        self.notify(NoticeKind::Error, message);
    }

    /// 装好设置中写明了语言服务器命令的语言和指定了程序的调试适配器的官方插件。
    pub(super) fn need_configured_plugins(&self) {
        let config = &self.config;
        let hosts = config.remote_hosts.values().map(|host| &host.lsp_commands);
        let commands: Vec<_> = std::iter::once(&config.lsp_commands).chain(hosts).collect();
        let configured = |language: &&str| {
            (commands.iter()).any(|map| map.get(*language).is_some_and(|list| !list.is_empty()))
        };
        let (lsp, debug) = (self.lsp_enabled(), self.debug_enabled());
        self.need_official(false, |official| {
            lsp && official.languages.iter().any(configured)
                || debug
                    && (official.debugger)
                        .is_some_and(|debugger| config.debug_adapters.contains_key(debugger.name))
        });
    }

    /// 用户开启模块 `module` 时，允许重新安装之前移除的官方插件。
    pub(in crate::app) fn enable_official_plugins(&mut self, module: ToolModule) {
        self.allow_official(|official| match module {
            ToolModule::Lsp => !official.languages.is_empty(),
            ToolModule::Debug => official.debugger.is_some(),
        });
    }

    /// 用户在设置中添加语言 `language` 时，安装它的官方插件，之前移除过的也重新安装。
    pub(in crate::app) fn add_official_language(&mut self, language: &str) {
        self.allow_official(|official| official.languages.contains(&language));
        self.need_official_language(language);
    }

    /// 官方插件的安装或读取已结束，继续等待它们的查找。
    pub(crate) fn official_plugins_settled(&mut self) {
        self.resume_waiting_debug();
        self.official_lsp_settled();
        self.request_redraw();
    }

    fn allow_official(&mut self, serves: impl Fn(&Official) -> bool) {
        for official in OFFICIAL.iter().filter(|official| serves(official)) {
            if self.config.plugins_active.get(official.id) == Some(&false) {
                self.config.plugins_active.remove(official.id);
            }
        }
        self.link.shared.official.forget_settled();
    }

    /// 序号为 `index` 的插件是否只提供语言服务器和调试适配器。
    pub(super) fn plugin_tools_only(&self, index: usize) -> bool {
        self.plugins.as_ref().is_some_and(|plugins| {
            let installed = plugins.catalog.as_ref().and_then(|c| c.plugins.get(index));
            installed
                .zip(plugins.on.get(index))
                .is_some_and(|(installed, status)| {
                    tools_only(installed, *status, &self.config, &self.state)
                })
        })
    }

    /// 插件模块关闭而仍要使用官方插件时，停下其余插件的界面与进程，只保留官方插件。
    pub(super) fn keep_official_plugins(&mut self) {
        self.close_plugin_module();
        let Some(plugins) = &mut self.plugins else {
            return;
        };
        plugins.pages = std::mem::take(&mut plugins.pages)
            .detached_pages()
            .unwrap_or_default();
        if let Some(catalog) = &plugins.catalog {
            plugins.catalog = Some(Arc::new(catalog.keeping_official()));
        }
    }

    /// 关闭插件模块的对话框、输入和页面，并停止代码插件的进程。
    pub(super) fn close_plugin_module(&mut self) {
        let form = self.overlays.form_dialog.as_ref();
        if matches!(
            form.map(|dialog| &dialog.kind),
            Some(crate::app::git::form::FormKind::PluginGit(_))
        ) {
            self.close_form_dialog();
        }
        self.overlays.parked_plugin_input = None;
        self.close_plugin_input();
        self.reset_preview_pages();
        self.detach_pages(None);
        self.stop_code_plugins();
        self.preview.pages = Default::default();
    }
}

/// 含各语言服务器和调试适配器声明的示例清单。
#[cfg(test)]
pub(in crate::app) const SAMPLE_TOOLS: &str =
    include_str!("../../../../winc-config/testdata/tools.json");

#[cfg(test)]
impl App {
    /// 把示例清单作为官方插件 `winc.python` 装进插件目录 `root`，返回它的目录。
    pub(in crate::app) fn install_sample_tools(&mut self, root: &Path) -> PathBuf {
        let folder = root.join("winc.python");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("plugin.json"), SAMPLE_TOOLS.as_bytes()).unwrap();
        let scope = self.catalog_scope().unwrap();
        let catalog = PluginCatalog::load_scope(root.to_path_buf(), &scope, || true);
        let plugin = catalog.plugins[0].manifest.clone().unwrap();
        self.official_plugin_installed(PluginOperation::Installed {
            folder: folder.clone(),
            id: plugin.id,
            version: plugin.version,
            permissions: plugin.permissions,
            source: Some(PluginSource {
                url: REPOSITORY.to_owned(),
                commit: "a".repeat(40),
                path: Some("plugins/python".to_owned()),
                registry: None,
            }),
            tree: None,
            replaced_locally: false,
        });
        self.receive_plugins(Some(Arc::new(catalog)));
        folder
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 自动装好的语言插件只提供工具，不带来命令等其他内容，用户开启后才全部提供。移除后不再安装。
    #[test]
    fn a_language_plugin_provides_only_its_tools_until_it_is_turned_on() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        let config = Config {
            lsp_enabled: Some(true),
            plugins_enabled: Some(true),
            ..Config::default()
        };
        let mut app = App::for_test(winc_editor::Editor::default(), config);
        let folder = app.install_sample_tools(&root);
        assert_eq!(app.plugins.as_ref().unwrap().on, [PluginStatus::Off]);
        assert!(app.plugin_tools_only(0));
        assert!(app.contributions().unwrap().commands.is_empty());

        app.config.plugins_active.insert("winc.python".into(), true);
        app.refresh_plugins();
        assert!(!app.contributions().unwrap().commands.is_empty());

        let wanted = |missing| Wanted {
            official: by_id("winc.python").unwrap(),
            missing,
            replace: true,
            notify: false,
        };
        assert_eq!(wanted(true).check(&root), Ok(None));
        fs::remove_all(folder).unwrap();
        assert_eq!(wanted(true).check(&root), Ok(Some(None)));
        assert_eq!(wanted(false).check(&root), Ok(None));
    }
}
