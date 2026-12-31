mod catalog;
mod context;
pub mod detector;
mod host;
mod inspection;
mod management;
mod model;
mod policy;
mod quota;

use gateway_plugin_sdk::{
    Manifest,
    call::policy::AccountScheduleDecision,
    client::{AuthorError, ComposedPlugin, Empty, PluginBuilder, TypedReply, methods},
};
pub const PLUGIN_ID: &str = "myylw.codex-manager";
pub fn manifest() -> Result<Manifest, gateway_plugin_sdk::ManifestError> {
    Manifest::from_author_slice(include_bytes!("../../plugin.json"))
}
pub fn plugin() -> Result<ComposedPlugin, AuthorError> {
    PluginBuilder::from_json(include_bytes!("../../plugin.json"))?
        .on(methods::STATE_MIGRATE, inspection::storage::migrate)?
        .management(management::registration(), management::handle)?
        .on(methods::RECONCILE, |call| async move {
            inspection::reconcile(&call.host, &call.cancellation).await?;
            Ok(TypedReply::new(Empty {}))
        })?
        .on(methods::SCHEDULE_ACCOUNT, |call| async move {
            // 热路径只读排班，不能以巡检、账号目录或上游的可用性为前提。
            let mut result = AccountScheduleDecision::Delegate;
            if call.request.provider == "openai" && !call.request.candidates.is_empty() {
                match tokio::time::timeout(
                    std::time::Duration::from_millis(300),
                    host::get::<policy::Plan>(&call.host, "plan"),
                )
                .await
                {
                    Ok(Ok((plan, _))) => {
                        result = plan.schedule(&call.request.candidates, host::now())
                    }
                    Ok(Err(e)) if e.code == gateway_plugin_sdk::ErrorCode::Cancelled => {
                        return Err(e);
                    }
                    _ => {}
                }
            }
            Ok(TypedReply::new(result))
        })?
        .build()
}
