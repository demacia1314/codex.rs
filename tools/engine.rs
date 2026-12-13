use codex_arg0::arg0_dispatch_or_else;
use codex_utils_cli::CliConfigOverrides;

fn main() -> anyhow::Result<()> {
    arg0_dispatch_or_else(|paths| async move {
        let port = std::env::var("CODEX_RS_RELAY_PORT")?.parse::<u16>()?;
        let relay = format!(
            r#"model_providers.codex_relay={{name="codex-relay",base_url="http://127.0.0.1:{port}/v1",env_key="CODEX_RELAY_KEY",wire_api="responses",request_max_retries=0,stream_max_retries=0,supports_websockets=false}}"#
        );
        let overrides = CliConfigOverrides {
            raw_overrides: vec![relay],
        };
        codex_app_server::run_main(paths, overrides, Default::default(), false, false).await?;
        Ok(())
    })
}
