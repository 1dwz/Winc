//! 本窗口可用的语言服务器表，以及官方插件装好之前的等待。

use std::sync::{Arc, LazyLock};

use winc_config::plugin::{self, Server, Servers};
use winc_lsp::RootMarkers;

use super::*;

/// 返回随程序发布的清单中的服务器，不考虑插件是否已安装。首次使用时解析，其中的文案未翻译。
pub(crate) fn shipped() -> &'static Arc<Servers> {
    static SHIPPED: LazyLock<Arc<Servers>> =
        LazyLock::new(|| Arc::new(Servers::official(crate::app::plugins::shipped_plugins())));
    &SHIPPED
}

/// 返回名为 `name` 的服务器的各份声明。`servers` 中没有官方插件的声明时附上随程序发布的，使写在
/// 设置中的命令在没有安装官方插件时仍按原来的方式运行。
pub(super) fn named<'a>(
    servers: &'a Servers,
    name: &'a str,
) -> impl Iterator<Item = &'a Arc<Server>> {
    let known = servers.named(name).any(|server| server.official);
    (servers.named(name)).chain(shipped().named(name).filter(move |_| !known))
}

/// 返回运行服务器 `server` 的命令，带有插件声明的环境变量。
pub(super) fn command(server: &Server) -> winc_config::LspCommand {
    let mut command = winc_config::LspCommand::from(server.line.clone());
    command.env.clone_from(&server.env);
    command
}

/// 返回 `language` 的项目标记，`servers` 中没有时取随程序发布的。
pub(super) fn root_markers<'a>(servers: &'a Servers, language: &str) -> Vec<RootMarkers<'a>> {
    let mut markers = servers.root_markers(language);
    if markers.is_empty() {
        markers = shipped().root_markers(language);
    }
    (markers.iter())
        .map(|group| RootMarkers {
            files: &group.files,
            pick: match group.pick {
                plugin::RootPick::Nearest => winc_lsp::RootPick::Nearest,
                plugin::RootPick::Outermost => winc_lsp::RootPick::Outermost,
                plugin::RootPick::CargoWorkspace => winc_lsp::RootPick::CargoWorkspace,
            },
        })
        .collect()
}

impl App {
    /// 返回本窗口的插件提供的语言服务器。
    pub(in crate::app) fn lsp_servers(&self) -> Arc<Servers> {
        // 测试中没有读取插件时使用随程序发布的清单。
        #[cfg(test)]
        if self.contributions().is_none() {
            return Arc::clone(shipped());
        }
        (self.contributions()).map_or_else(Arc::default, |active| Arc::clone(&active.servers))
    }

    /// 返回设置中语言 `language` 的服务器表：官方插件仍在安装或读取时用随程序发布的清单。
    pub(super) fn lsp_servers_for(&self, language: &str) -> Arc<Servers> {
        match self.official_pending_language(language) {
            true => Arc::clone(shipped()),
            false => self.lsp_servers(),
        }
    }

    /// 返回服务器菜单的选项所指的各服务器，选项为其中的序号。随程序发布的服务器在前，插件装好
    /// 前后它们的序号不变。
    pub(in crate::app) fn lsp_choices(&self) -> Vec<Arc<Server>> {
        let servers = self.lsp_servers();
        let installed = |server: &Arc<Server>| {
            let own = (servers.named(&server.name)).find(|own| own.official);
            Arc::clone(own.unwrap_or(server))
        };
        let others = (servers.iter())
            .filter(|server| !server.official || shipped().named(&server.name).next().is_none());
        (shipped().iter().map(installed))
            .chain(others.cloned())
            .collect()
    }

    /// 语言 `language` 的官方插件仍在安装或读取时登记文档 `id` 的查找并返回 `true`，装好后再查找。
    pub(super) fn awaits_official_lsp(
        &mut self,
        id: DocumentId,
        path: &Path,
        language: &'static str,
        request: ProbeRequest,
    ) -> bool {
        self.need_official_language(language);
        let waiting = self.official_pending_language(language);
        if waiting {
            self.lsp.pending.insert(
                id,
                Lookup {
                    ticket: Arc::default(),
                    path: path.to_path_buf(),
                    language,
                    request,
                    waiting,
                },
            );
        }
        waiting
    }

    /// 官方插件的安装或读取已结束：继续等待中的查找，刷新设置页的各行。
    pub(in crate::app) fn official_lsp_settled(&mut self) {
        let ready: Vec<_> = (self.lsp.pending.iter())
            .filter(|(_, lookup)| {
                lookup.waiting && !self.official_pending_language(lookup.language)
            })
            .map(|(&id, lookup)| (id, lookup.request))
            .collect();
        for (id, request) in ready {
            self.lsp.pending.remove(&id);
            self.probe_lsp_requested(id, request);
        }
        if self.settings.open {
            self.refresh_lsp_rows();
            self.settings.cache = None;
        }
    }
}
