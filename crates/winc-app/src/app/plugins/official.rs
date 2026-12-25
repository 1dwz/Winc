//! 随程序发布的官方语言插件：用到某种语言的语言服务器或调试适配器时，自动把该语言的插件装进插件
//! 目录，之后与其他插件一样更新和移除。没有开启的官方插件只提供语言服务器和调试适配器，插件
//! 模块关闭时也是如此。

use std::cell::RefCell;
use std::sync::LazyLock;

use super::*;
use winc_config::{PluginSource, RegistrySource, RegistryStatus};

/// 官方插件所服务的模块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ToolModule {
    Lsp,
    Debug,
}

/// 随程序发布的一个插件。
struct Official {
    id: &'static str,
    /// 打开这些语言的文件时需要本插件的语言服务器。
    languages: &'static [&'static str],
    /// 使用这些类型的调试配置时需要本插件的调试适配器。
    debuggers: &'static [&'static str],
    /// 插件在官方仓库中的目录。
    path: &'static str,
    /// 相对于插件目录的路径与内容，第一项为清单。
    files: &'static [(&'static str, &'static str)],
}

macro_rules! official {
    ($name:literal, $languages:expr, $debuggers:expr, [$($file:literal),*]) => {
        Official {
            id: concat!("winc.", $name),
            languages: &$languages,
            debuggers: &$debuggers,
            path: concat!("plugins/", $name),
            files: &[
                official!(@file $name, "plugin.json"),
                official!(@file $name, "LICENSE"),
                official!(@file $name, "locales/en-US.json"),
                official!(@file $name, "locales/zh-CN.json"),
                $(official!(@file $name, $file)),*
            ],
        }
    };
    (@file $name:literal, $file:literal) => {
        (
            $file,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/plugins/",
                $name,
                "/",
                $file
            )),
        )
    };
}

/// 设置页按此顺序列出各插件的语言和调试适配器。
const OFFICIAL: [Official; 9] = [
    official!(
        "python",
        ["python"],
        ["python"],
        [
            "icons/environment.svg",
            "icons/test-file.svg",
            "snippets/python.json"
        ]
    ),
    official!("go", ["go"], ["go"], ["icons/lint.svg", "snippets/go.json"]),
    official!(
        "javascript",
        ["javascript", "typescript", "tsx", "vue"],
        ["node"],
        [
            "icons/lint.svg",
            "icons/node.svg",
            "icons/test-file.svg",
            "snippets/common.json",
            "snippets/javascript.json",
            "snippets/react.json",
            "snippets/typescript.json"
        ]
    ),
    official!(
        "c-cpp",
        ["c", "cpp"],
        ["lldb"],
        ["snippets/c.json", "snippets/cpp.json"]
    ),
    official!(
        "rust",
        ["rust"],
        ["lldb"],
        [
            "icons/lint.svg",
            "icons/test-file.svg",
            "snippets/rust.json"
        ]
    ),
    official!("lua", ["lua"], [], ["icons/build.svg"]),
    official!("latex", ["latex"], [], ["icons/build.svg"]),
    official!("vue", ["vue"], [], []),
    official!("qml", ["qml"], [], []),
];

/// 官方仓库的地址与所有者、仓库的数字标识。
const REPOSITORY: &str = "https://github.com/DEEIX-AI/winc-plugins";
const IDENTITY: (u64, u64) = (282_221_413, 1_486_748_215);

/// 随程序发布的清单要求的 Winc 版本，发布前的程序版本号可能较低。
pub(super) const WINC: &str = "0.4.0";

/// 随程序发布的版本没有对应的提交，以全零的提交号记录，市场中的更高版本仍可更新。
const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

fn by_id(id: &str) -> Option<&'static Official> {
    OFFICIAL.iter().find(|official| official.id == id)
}

/// 返回随程序发布的各插件的清单，首次使用时解析，其中的文案未翻译。
pub(in crate::app) fn shipped() -> &'static [Plugin] {
    static SHIPPED: LazyLock<Vec<Plugin>> = LazyLock::new(|| {
        (OFFICIAL.iter())
            .filter_map(|official| Plugin::parse(official.files[0].1, WINC).ok())
            .collect()
    });
    &SHIPPED
}

/// 插件 `plugin` 是否为不高于随程序发布的版本的官方插件，本程序总是支持这些版本。
pub(super) fn supports(plugin: &Plugin) -> bool {
    shipped().iter().any(|own| {
        own.id == plugin.id && winc_config::compare_versions(&plugin.version, &own.version).is_le()
    })
}

/// 标识 `id` 是否为随程序发布的官方插件。
pub(super) fn is_official(id: &str) -> bool {
    by_id(id).is_some()
}

/// 返回官方插件在官方仓库中的来源。
fn source(official: &Official) -> PluginSource {
    PluginSource {
        url: REPOSITORY.to_owned(),
        commit: NO_COMMIT.to_owned(),
        path: Some(official.path.to_owned()),
        registry: Some(Box::new(RegistrySource {
            identity: Some(IDENTITY),
            status: RegistryStatus::Active,
        })),
    }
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
            by_id(&plugin.id).is_some_and(|official| {
                installed.shipped
                    || (state.plugin_source(official.id))
                        .is_some_and(|from| is_ours(from, official))
            })
        })
}

/// 来源 `from` 是否为官方仓库。
fn is_ours(from: &PluginSource, official: &Official) -> bool {
    from.same_repository(REPOSITORY) || from.same_origin(&source(official))
}

/// 插件目录 `folder` 中标识为 `id` 的插件，清单是否与随程序发布的相同。
pub(super) fn is_shipped(folder: &Path, id: &str) -> bool {
    by_id(id).is_some_and(|official| {
        manifest_text(&folder.join("plugin.json")).is_ok_and(|text| text == official.files[0].1)
    })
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
    /// 正在后台检查和写入。
    Installing,
    /// 已写入，等待读取序号不小于此值的插件清单。
    Written(u64),
    /// 已装好、不需要安装或安装失败。
    Settled,
}

/// 本次运行中需要过的官方插件，各窗口共用。
#[derive(Debug, Default)]
pub(crate) struct OfficialInstalls(RefCell<BTreeMap<&'static str, Progress>>);

impl OfficialInstalls {
    /// 记录插件 `id` 的后台安装已结束，`written` 为包含它的插件清单的读取序号。
    pub(crate) fn finish(&self, id: &'static str, written: Option<u64>) {
        let progress = written.map_or(Progress::Settled, Progress::Written);
        self.0.borrow_mut().insert(id, progress);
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
        self.0
            .borrow_mut()
            .retain(|_, progress| *progress != Progress::Settled);
    }

    fn pending(&self, id: &str) -> bool {
        (self.0.borrow().get(id)).is_some_and(|progress| *progress != Progress::Settled)
    }

    /// 登记插件 `id` 开始安装，本次运行已登记过时返回 `false`。
    fn begin(&self, id: &'static str) -> bool {
        let mut installs = self.0.borrow_mut();
        let new = !installs.contains_key(id);
        installs.entry(id).or_insert(Progress::Installing);
        new
    }
}

/// 在插件目录 `root` 中装好插件 `official`，返回是否写入。
///
/// 没有安装时，`missing` 允许才写入。已安装的版本较旧时，`replace` 允许才换成随程序发布的版本。
fn install_shipped(
    root: &Path,
    official: &Official,
    missing: bool,
    replace: bool,
) -> Result<bool, String> {
    let shipped = Plugin::parse(official.files[0].1, WINC)?;
    let current = match read_manifest(&root.join(official.id)) {
        Ok(plugin) if plugin.id == official.id => Some(Some(plugin.version)),
        _ => install::installed(root, official.id)?.map(|(_, version)| version),
    };
    let write = match current {
        None => missing,
        Some(version) => {
            replace
                && version.is_none_or(|version| {
                    winc_config::compare_versions(&version, &shipped.version).is_lt()
                })
        }
    };
    if !write {
        return Ok(false);
    }
    let temp = install::create_temp_dir(root)?;
    let source = temp.path().join(official.id);
    for (name, text) in official.files {
        let path = source.join(name);
        (path.parent().map_or(Ok(()), fs::create_dir_all))
            .and_then(|()| fs::write(&path, text.as_bytes()))
            .map_err(install::path_problem(&path))?;
    }
    install::install(install::prepare_folder(source, root)?).map(|_| true)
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

    /// 需要语言 `language` 的语言服务器：后台装好提供它的官方插件，已装好时不做任何事。
    pub(in crate::app) fn need_official_language(&self, language: &str) {
        if self.lsp_enabled() {
            self.need_official(|official| official.languages.contains(&language));
        }
    }

    /// 需要类型为 `kind` 的调试适配器：后台装好提供它的官方插件，已装好时不做任何事。
    pub(in crate::app) fn need_official_debugger(&self, kind: &str) {
        if self.debug_enabled() {
            self.need_official(|official| official.debuggers.contains(&kind));
        }
    }

    /// 提供语言 `language` 的语言服务器的官方插件是否仍在安装或读取。
    pub(in crate::app) fn official_pending_language(&self, language: &str) -> bool {
        self.lsp_enabled()
            && self.official_pending(|official| official.languages.contains(&language))
    }

    /// 提供类型为 `kind` 的调试适配器的官方插件是否仍在安装或读取。
    pub(in crate::app) fn official_pending_debugger(&self, kind: &str) -> bool {
        self.debug_enabled() && self.official_pending(|official| official.debuggers.contains(&kind))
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

    /// 后台检查并安装符合 `serves` 的官方插件。没有事件循环（测试中）时不安装。
    fn need_official(&self, serves: impl Fn(&Official) -> bool) {
        let (Some(proxy), Some(root)) = (&self.link.proxy, winc_config::plugins_dir()) else {
            return;
        };
        for official in OFFICIAL.iter().filter(|official| serves(official)) {
            if !self.link.shared.official.begin(official.id) {
                continue;
            }
            // 用户移除的插件记为关闭，不再自动安装。
            let missing = self.config.plugins_active.get(official.id) != Some(&false);
            let replace =
                (self.state.plugin_source(official.id)).is_some_and(|from| is_ours(from, official));
            let (proxy, root) = (proxy.clone(), root.clone());
            winc_editor::background::spawn_blocking(move || {
                let result = install_shipped(&root, official, missing, replace);
                let written = result.unwrap_or_else(|problem| {
                    eprintln!("winc: {problem}");
                    false
                });
                let _ = proxy.send_event(UserEvent::OfficialPlugin(official.id, written));
            });
        }
    }

    /// 装好设置中写明了语言服务器命令的语言和指定了程序的调试适配器的官方插件。
    pub(super) fn need_configured_plugins(&self) {
        let hosts = self
            .config
            .remote_hosts
            .values()
            .map(|host| &host.lsp_commands);
        for commands in std::iter::once(&self.config.lsp_commands).chain(hosts) {
            for (language, _) in commands.iter().filter(|(_, list)| !list.is_empty()) {
                self.need_official_language(language);
            }
        }
        for kind in self.config.debug_adapters.keys() {
            self.need_official_debugger(kind);
        }
    }

    /// 用户开启模块 `module` 时，允许重新安装之前移除的官方插件。
    pub(in crate::app) fn enable_official_plugins(&mut self, module: ToolModule) {
        self.allow_official(|official| match module {
            ToolModule::Lsp => !official.languages.is_empty(),
            ToolModule::Debug => !official.debuggers.is_empty(),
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

    /// 批准内容与随程序发布的相同的官方插件，并记下官方仓库为其来源。
    ///
    /// 没有开启的官方插件只提供语言服务器和调试适配器，开启对应模块即已同意使用。
    pub(super) fn approve_official_plugins(&mut self) {
        let catalog = self.plugins.as_ref().and_then(|p| p.catalog.as_ref());
        let fresh: Vec<_> = (catalog.into_iter())
            .flat_map(|catalog| &catalog.plugins)
            .filter(|plugin| plugin.shipped)
            .filter_map(InstalledPlugin::approval)
            .filter(|approval| {
                (self.state)
                    .plugin_grants(approval.key(), &approval.version, &approval.permissions)
                    .is_none()
            })
            .collect();
        for approval in fresh {
            let Some(official) = by_id(&approval.id) else {
                continue;
            };
            self.update_state(move |state| {
                state.approve_plugin(approval.key(), &approval.version, &approval.permissions);
                state.record_plugin_source(official.id, source(official));
            });
        }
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

/// 把全部官方插件装进插件目录 `root`，返回其中的插件清单。
#[cfg(all(test, unix))]
pub(in crate::app) fn shipped_catalog(root: &Path) -> Arc<PluginCatalog> {
    for official in &OFFICIAL {
        assert_eq!(install_shipped(root, official, true, false), Ok(true));
    }
    Arc::new(PluginCatalog::load(root.to_path_buf(), &[], || true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 语言插件装好后只提供工具，不带来命令等其他内容，用户开启后才全部提供。移除后不再安装。
    #[test]
    fn a_language_plugin_provides_only_its_tools_until_it_is_turned_on() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("plugins");
        fs::create_dir_all(&root).unwrap();
        let config = Config {
            lsp_enabled: Some(true),
            plugins_enabled: Some(true),
            ..Config::default()
        };
        let mut app = App::for_test(winc_editor::Editor::default(), config);
        let python = by_id("winc.python").unwrap();
        assert_eq!(install_shipped(&root, python, true, false), Ok(true));
        assert_eq!(install_shipped(&root, python, true, true), Ok(false));
        let scope = app.catalog_scope().unwrap();
        let catalog = PluginCatalog::load_scope(root.clone(), &scope, || true);
        app.receive_plugins(Some(Arc::new(catalog)));
        assert_eq!(app.plugins.as_ref().unwrap().on, [PluginStatus::Off]);
        assert!(app.plugin_tools_only(0));
        assert!(app.contributions().unwrap().commands.is_empty());

        app.config.plugins_active.insert("winc.python".into(), true);
        app.refresh_plugins();
        assert!(!app.contributions().unwrap().commands.is_empty());

        fs::remove_all(root.join("winc.python")).unwrap();
        assert_eq!(install_shipped(&root, python, false, true), Ok(false));
    }
}
