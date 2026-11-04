//! Exact-generation cleanup only for connections created through this parent.
//! Revoked renderer authority is never revived. The retained transport can send
//! only a fixed disconnect; every unconfirmed result stays durably unknown.
use super::*;
use std::sync::atomic::Ordering;
fn belongs(child: &Connection, root: &Connection, all: &[Arc<Connection>]) -> bool {
    let mut current = child;
    for _ in 0..MAX_HOSTS {
        let Some(n) = &current.nested else {
            return false;
        };
        if n.parent_profile == root.profile_id && n.parent_generation == root.generation {
            return true;
        }
        let Some(parent) = all.iter().find(|p| {
            p.data == root.data
                && p.profile_id == n.parent_profile
                && p.generation == n.parent_generation
        }) else {
            return false;
        };
        current = parent;
    }
    false
}
pub(super) fn register(child: &Connection) -> Result<()> {
    let n = child.nested.as_ref().context("下级记录缺失")?;
    child.store.put("remote_nested_owner",&n.owner_key,json!({"id":n.owner_key,"profile_id":child.profile_id,"generation":child.generation,"host_id":child.host_id,"parent_profile_id":n.parent_profile,"parent_generation":n.parent_generation,"remote_profile_id":n.remote_profile,"remote_generation":n.remote_generation,"status":"active","created_at":crate::types::now(),"automatic_retry":false}))?;
    Ok(())
}
fn owner(child: &Connection, receipt: &Value) -> Result<()> {
    let n = child.nested.as_ref().context("下级记录缺失")?;
    if let Some(mut value) = child.store.entity("remote_nested_owner", &n.owner_key)? {
        value["status"] = json!(if receipt["status"] == "completed" {
            "closed"
        } else {
            "unknown"
        });
        value["cleanup_id"] = receipt["id"].clone();
        value["updated_at"] = json!(crate::types::now());
        child
            .store
            .put("remote_nested_owner", &n.owner_key, value)?;
    }
    Ok(())
}
pub(super) async fn one(
    child: Arc<Connection>,
    parent: Option<Arc<Connection>>,
    deadline: tokio::time::Instant,
) -> Result<Value> {
    let n = child.nested.as_ref().context("下级连接记录缺失")?;
    let op = crate::types::id("nested-disconnect");
    let mut receipt = json!({"id":op,"profile_id":child.profile_id,"generation":child.generation,"host_id":child.host_id,"remote_profile_id":n.remote_profile,"remote_generation":n.remote_generation,"parent_profile_id":n.parent_profile,"parent_generation":n.parent_generation,"status":"unknown","created_at":crate::types::now(),"automatic_retry":false,"effect":"仅关闭本层创建或用户明确关闭的原远端代次；网络未知时保留回执"});
    child
        .store
        .put("remote_nested_disconnect", &op, receipt.clone())?;
    owner(&child, &receipt)?;
    if let Some(parent) = parent {
        let sent = async {
            // peer_request deliberately does not grant renderer access or select the
            // canceled authority token. Only this fixed exact-generation cleanup uses it.
            let response = peer_request(
                &parent,
                reqwest::Method::POST,
                &format!("/api/remote-hosts/{}/disconnect", n.remote_profile),
            )?
            .json(&json!({"generation":n.remote_generation}))
            .send()
            .await?;
            ensure!(response.status().is_success(), "远端原代次关闭未确认");
            let response = read_json(response, 16000).await?;
            ensure!(
                response["disconnected"] == n.remote_profile,
                "远端关闭回执不符"
            );
            Ok::<_, anyhow::Error>(())
        };
        if tokio::time::timeout_at(deadline, sent)
            .await
            .is_ok_and(|v| v.is_ok())
        {
            receipt["status"] = json!("completed");
            receipt["finished_at"] = json!(crate::types::now());
            child
                .store
                .put("remote_nested_disconnect", &op, receipt.clone())?;
            owner(&child, &receipt)?;
        }
    }
    Ok(receipt)
}
pub(super) async fn many(all: &[Arc<Connection>], root: Option<&Connection>) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut layers = std::collections::BTreeMap::<usize, Vec<Arc<Connection>>>::new();
    for child in all
        .iter()
        .filter(|child| {
            root.is_none_or(|root| child.data == root.data && belongs(child, root, all))
        })
        .filter(|child| {
            child
                .nested
                .as_ref()
                .is_some_and(|n| n.owned.swap(false, Ordering::AcqRel))
        })
    {
        layers
            .entry(child.lineage.len())
            .or_default()
            .push(child.clone());
    }
    // Deepest first preserves the fixed route needed to reach descendants.
    // Each layer runs in parallel and every layer shares the same 4s deadline.
    for (_, children) in layers.into_iter().rev() {
        let work = children
            .into_iter()
            .filter_map(|child| {
                let n = child.nested.as_ref()?;
                let parent = all
                    .iter()
                    .find(|p| {
                        p.data == child.data
                            && p.profile_id == n.parent_profile
                            && p.generation == n.parent_generation
                    })
                    .cloned();
                Some(one(child, parent, deadline))
            })
            .collect::<Vec<_>>();
        for result in futures::future::join_all(work).await {
            let _ = result;
        }
    }
}
