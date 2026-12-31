use gateway_plugin_sdk::{
    CallBudgets, Stage,
    client::{PluginSession, SessionConfig},
};
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = PluginSession::accept(
        tokio::io::stdin(),
        tokio::io::stdout(),
        SessionConfig::default(),
    )
    .await?;
    session.set_call_budgets(CallBudgets::from([
        (Stage::Management, 120000),
        (Stage::Maintenance, 120000),
    ]))?;
    session.run(cpr_codex_manager::plugin()?).await?;
    Ok(())
}
