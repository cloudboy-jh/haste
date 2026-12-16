//! Tool registry: the curated Cua Driver toolset plus any local tools
//! (the CDP client lands here once the browser-attach question is settled).

use crate::agent::cua::CuaClient;
use crate::agent::model::ToolSpec;
use crate::error::{Error, Result};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub trait LocalTool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn call(&self, arguments: Value) -> BoxFuture<'_, Result<String>>;
}

pub struct ToolRegistry {
    cua: Option<Arc<CuaClient>>,
    cua_specs: Vec<ToolSpec>,
    local: HashMap<String, Arc<dyn LocalTool>>,
    order: Vec<String>,
}

impl ToolRegistry {
    pub fn from_cua(cua: Arc<CuaClient>) -> Self {
        let cua_specs = cua.tool_specs();
        let order = cua_specs.iter().map(|s| s.name.clone()).collect();
        Self {
            cua: Some(cua),
            cua_specs,
            local: HashMap::new(),
            order,
        }
    }

    pub fn empty() -> Self {
        Self {
            cua: None,
            cua_specs: Vec::new(),
            local: HashMap::new(),
            order: Vec::new(),
        }
    }

    pub fn add_local(&mut self, tool: Arc<dyn LocalTool>) {
        let name = tool.spec().name;
        self.order.push(name.clone());
        self.local.insert(name, tool);
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.order
            .iter()
            .filter_map(|name| {
                if let Some(tool) = self.local.get(name) {
                    Some(tool.spec())
                } else {
                    self.cua_specs.iter().find(|s| &s.name == name).cloned()
                }
            })
            .collect()
    }

    pub fn has(&self, name: &str) -> bool {
        self.local.contains_key(name)
            || self
                .cua
                .as_ref()
                .map(|c| c.has_tool(name))
                .unwrap_or(false)
    }

    pub async fn run(&self, name: &str, arguments: Value) -> Result<String> {
        if let Some(tool) = self.local.get(name) {
            return tool.call(arguments).await;
        }
        if let Some(cua) = &self.cua {
            if cua.has_tool(name) {
                return cua.call(name, arguments).await;
            }
        }
        Err(Error::new(format!("unknown tool `{name}`")))
    }

    /// Release anything the driver was holding. Best effort, idempotent.
    pub async fn cleanup(&self) {
        if let Some(cua) = &self.cua {
            cua.cleanup().await;
        }
    }

    pub fn cua(&self) -> Option<&Arc<CuaClient>> {
        self.cua.as_ref()
    }
}
