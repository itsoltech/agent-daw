use super::*;
use cadenza_core::ParamTarget;

fn context() -> (tempfile::TempDir, Context) {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context {
        session: cadenza_mcp::Session::with_plugin_cache(dir.path().join("plugins.json")),
        refs: Default::default(),
        home: dir.path().into(),
        epoch: 1,
        rev: 0,
    };
    (dir, ctx)
}

async fn command(ctx: &mut Context, line: &str) -> Result<Value> {
    let data = run(ctx, &shell_words::split(line)?).await?;
    ctx.refresh();
    ctx.project().validate()?;
    Ok(data)
}

#[tokio::test]
async fn catalog_and_parameter_ids_survive_paging_and_filtering() -> Result<()> {
    let (_dir, mut ctx) = context();
    let result = command(
        &mut ctx,
        "plugin list --format builtin --role effect --query compressor",
    )
    .await?;
    let effect = &result["devices"][0];
    assert_eq!(effect["id"], "@d1");
    assert_eq!(effect["format"], "builtin");
    assert_eq!(effect["key"], "builtin:compressor");
    let page = command(&mut ctx, "inspect @d1 --params --offset 1 --limit 1").await?;
    assert_eq!(page["params"][0]["id"], "@param1");
    assert_eq!(page["params"][0]["key"], "ratio");
    assert_eq!(page["next_offset"], 2);
    let filtered = command(&mut ctx, "inspect @d1 --params Threshold").await?;
    assert_eq!(filtered["matched"], 1);
    assert_eq!(filtered["params"][0]["unit"], "dB");
    assert_eq!(filtered["params"][0]["id"], "@param2");
    assert_eq!(
        command(&mut ctx, "fx add master @d1").await?["device"],
        "@f1"
    );
    command(&mut ctx, "fx set @f1 @param2 -21 --unit dB").await?;
    command(&mut ctx, "fx set @f1 attack 0.02s").await?;
    let current = command(&mut ctx, "inspect @f1 --params --query threshold").await?;
    assert_eq!(current["params"][0]["id"], "@param2");
    assert_eq!(current["params"][0]["value"], -21.0);
    assert_eq!(ctx.project().master.inserts[0].params["attack"], 20.0);
    command(&mut ctx, "fx add master builtin:gain").await?;
    command(&mut ctx, "fx reorder @f2 0").await?;
    assert!(command(&mut ctx, "fx set @f2 @param2 -15").await.is_err());
    assert!(
        command(&mut ctx, "fx set @f1 threshold -2Hz")
            .await
            .is_err()
    );
    assert!(command(&mut ctx, "fx set @f1 threshold 5dB").await.is_err());
    command(&mut ctx, "fx reset @f1 threshold").await?;
    command(&mut ctx, "fx bypass @f1 on").await?;
    let compressor = &ctx.project().master.inserts[1];
    assert!(compressor.bypass && !compressor.params.contains_key("threshold"));
    command(&mut ctx, "fx remove @f1").await?;
    assert!(command(&mut ctx, "inspect @f1").await.is_err());
    Ok(())
}

#[tokio::test]
async fn routing_and_send_automation_follow_ids() -> Result<()> {
    let (_dir, mut ctx) = context();
    let created = command(&mut ctx, "track add Bass --type midi").await?;
    assert_eq!(created["track"], "@t1");
    assert_eq!(created["device"], "@i1");
    command(&mut ctx, "track add Room --type bus").await?;
    command(&mut ctx, "track add Group --type bus").await?;
    command(&mut ctx, "track reorder @b1 --index 0").await?;
    command(&mut ctx, "track update @t1 --name Synth --color '#aabbcc'").await?;
    command(&mut ctx, "mix gain @t1 -6dB").await?;
    command(&mut ctx, "mix pan @t1 -0.25").await?;
    command(&mut ctx, "mix solo @t1 on").await?;
    command(&mut ctx, "mix mute @b1 on").await?;
    command(&mut ctx, "mix gain master -3dB").await?;
    command(&mut ctx, "mix pan master 0.125").await?;
    command(&mut ctx, "mix route @t1 @b2").await?;
    command(&mut ctx, "mix route @b2 @b1").await?;
    let before = ctx.session.change_key();
    assert!(command(&mut ctx, "mix route @b1 @b2").await.is_err());
    assert!(command(&mut ctx, "mix send @b1 @t1 -12").await.is_err());
    assert!(command(&mut ctx, "mix solo master on").await.is_err());
    assert!(command(&mut ctx, "mix mute master on").await.is_err());
    assert!(command(&mut ctx, "mix pan @t1 -2").await.is_err());
    assert_eq!(ctx.session.change_key(), before);
    let send = command(&mut ctx, "mix send @t1 @b1 -16dB --pre").await?;
    command(
        &mut ctx,
        "automation set @t1 send:@b1 --point 0,-12 --point 4,-6 --unit dB",
    )
    .await?;
    let changed = command(&mut ctx, "mix send @t1 @b1 -10").await?;
    assert_eq!(changed["send"], send["send"]);
    let bass = &ctx.project().tracks[1];
    assert_eq!(bass.name, "Synth");
    assert_eq!(bass.channel.volume_db, -6.0);
    assert_eq!(bass.channel.pan, -0.25);
    assert!(bass.channel.solo && ctx.project().tracks[0].channel.mute);
    assert_eq!(ctx.project().master.volume_db, -3.0);
    assert_eq!(ctx.project().master.pan, 0.125);
    assert_eq!(bass.channel.sends.len(), 1);
    let send = &bass.channel.sends[0];
    assert!(send.pre_fader);
    assert_eq!(send.level_db, -10.0);
    assert_eq!(
        ctx.project().automation[0].address.target,
        ParamTarget::Send { send: send.id }
    );
    command(&mut ctx, "mix send @t1 @b1 off").await?;
    assert!(ctx.project().automation.is_empty());
    command(&mut ctx, "track delete @b2").await?;
    assert_eq!(ctx.project().tracks[1].channel.output, Output::Master);
    Ok(())
}

#[tokio::test]
async fn automation_validates_whole_lane_and_detaches_old_instrument() -> Result<()> {
    let (_dir, mut ctx) = context();
    command(&mut ctx, "track add Pad --instrument builtin:poly_synth").await?;
    command(
        &mut ctx,
        "automation set @t1 volume --point 16,-3 --point 0,-6,smooth --unit dB",
    )
    .await?;
    for bad in [
        "--point -1,0",
        "--point 0,14",
        "--point 0,0 --point 0.00001,-1",
        "--point NaN,1",
        "",
    ] {
        assert!(
            command(&mut ctx, &format!("automation set @t1 volume {bad}"))
                .await
                .is_err()
        );
    }
    let lane = &ctx.project().automation[0];
    assert_eq!(lane.points.len(), 2);
    assert_eq!(lane.points[0].value, -6.0);
    assert_eq!(lane.points[0].shape, cadenza_model::PointShape::Smooth);
    command(&mut ctx, "automation clear @t1 volume").await?;
    let value =
        command(&mut ctx, "inspect @i1 --params --limit 1").await?["params"][0]["default"].clone();
    command(
        &mut ctx,
        &format!("automation set @i1 @param1 --point 0,{value}"),
    )
    .await?;
    command(
        &mut ctx,
        "track update @t1 --instrument builtin:electric_piano",
    )
    .await?;
    assert!(ctx.project().automation.is_empty());
    assert!(command(&mut ctx, "inspect @i1").await.is_err());
    assert!(
        command(&mut ctx, "track add Invalid --instrument builtin:gain")
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn sidechain_reports_the_source_and_rejects_feedback() -> Result<()> {
    let (_dir, mut ctx) = context();
    command(&mut ctx, "track add Kick").await?;
    command(&mut ctx, "track add Bass").await?;
    command(&mut ctx, "fx add @t2 builtin:compressor").await?;
    command(&mut ctx, "fx add @t1 builtin:compressor").await?;
    command(&mut ctx, "fx sidechain @f1 @t1 --pre").await?;
    let info = command(&mut ctx, "inspect @f1").await?;
    assert_eq!(info["track"], "@t2");
    assert_eq!(info["sidechain_input"], true);
    assert_eq!(info["sidechain"], json!({"track":"@t1","pre_fader":true}));
    assert!(command(&mut ctx, "fx sidechain @f2 @t2").await.is_err());
    command(&mut ctx, "fx sidechain @f1 none").await?;
    command(&mut ctx, "fx sidechain @f2 @t2").await?;
    Ok(())
}

#[test]
fn lsp_gain_is_an_amplitude_and_other_plugins_do_not_inherit_this_conversion() -> Result<()> {
    use cadenza_mcp::convert::DeviceRef;
    use cadenza_plugin_host::PluginDescriptor;
    let mut plugin: PluginDescriptor = serde_json::from_value(json!({
        "format":"vst3", "id":"647370206B31732020202020756E7363", "name":"Compressor Stereo",
        "vendor":"LSP VST3", "version":"1.0.42", "path":"fixture.vst3", "role":"effect",
        "description":"", "features":[], "audio_inputs":2, "audio_outputs":2, "note_input":false,
        "latency_samples":0,
        "params":[
            {"id":"409613204", "name":"Output gain", "module":"", "min":0.0, "max":999.9996337890625, "default":1.0, "stepped":false,"automatable":true},
            {"id":"420714220", "name":"Attack threshold", "module":"", "min":0.0009999999310821295, "max":1.0, "default":0.25119003653526306, "stepped":false,"automatable":true}
        ]
    }))?;
    let units = |p: &PluginDescriptor| {
        params::parameters(DeviceRef::Plugin(p))
            .map(|p| p.unit)
            .collect::<Vec<_>>()
    };
    let lsp = units(&plugin);
    assert!((params::number("-6.0206dB", lsp[0])? - 0.5).abs() < 1e-6);
    assert!((params::number("-18dB", lsp[1])? - 0.12589254).abs() < 1e-6);
    plugin.vendor = "Other".to_owned();
    assert!(params::number("-18dB", units(&plugin)[1]).is_err());
    assert_eq!(params::number("0.5", units(&plugin)[0])?, 0.5);
    Ok(())
}
