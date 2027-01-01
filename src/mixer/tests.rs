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
async fn vocal_tune_edits_only_the_first_pitch_corrector_and_keeps_midi() -> Result<()> {
    let (_dir, mut ctx) = context();
    for line in [
        "track add Vocal",
        "track add Melody --type midi",
        "fx add @t1 builtin:gain",
        "fx add @t1 builtin:pitch_correct --preset 'MIDI Melody'",
        "fx add @t1 builtin:pitch_correct",
        "fx bypass @f2 on",
        "fx set @f2 reference 442Hz",
        "automation set @f2 amount --point 0,95",
    ] {
        command(&mut ctx, line).await?;
    }
    let melody = ctx.refs.track("@t2")?;
    tracks::set_midi_input(
        &mut ctx.session,
        tracks::SetMidiInputArgs {
            track_id: Some(ctx.refs.track("@t1")?),
            device_id: ctx.refs.device("@f2")?,
            source_track_id: Some(melody),
        },
    )?;
    let before = ctx.project().clone();
    let edit = command(
        &mut ctx,
        "vocal tune @t1 --retune 0.02s --amount 75% --style 'trap tune' --key Bb --scale 'harmonic minor'",
    ).await?;
    assert_eq!(edit["device"], "@f2");
    let inserts = &ctx.project().tracks[0].channel.inserts;
    assert_eq!(inserts.len(), 3);
    assert_eq!(inserts[2], before.tracks[0].channel.inserts[2]);
    let fx = &inserts[1];
    assert!(fx.bypass);
    assert_eq!(fx.midi_input, Some(melody));
    assert_eq!(fx.params["midi"], 2.0);
    assert_eq!(fx.params["reference"], 442.0);
    assert_eq!(fx.params["retune"], 20.0);
    assert_eq!(fx.params["amount"], 75.0);
    assert_eq!(fx.params["humanize"], 5.0);
    assert_eq!(fx.params["key"], 10.0);
    assert_eq!(fx.params["scale"], 3.0);
    assert_eq!(ctx.project().automation, before.automation);
    ctx.session.document_mut().undo()?;
    assert_eq!(ctx.project(), &before);
    Ok(())
}

#[tokio::test]
async fn vocal_tune_rejects_invalid_settings_and_non_editable_tracks() -> Result<()> {
    let (dir, mut ctx) = context();
    command(&mut ctx, "track add Vocal").await?;
    command(&mut ctx, "track add Synth --type midi").await?;
    command(&mut ctx, "track add Bus --type bus").await?;
    command(&mut ctx, "track add Group --type folder").await?;
    let before = ctx.session.change_key();
    for bad in [
        "master",
        "@t2",
        "@b1",
        "@t3",
        "@t1 --style 'Octave Up'",
        "@t1 --key A4",
        "@t1 --scale nonsense",
        "@t1 --live 0.5",
        "@t1 --formant -4.1",
        "@t1 --tolerance 51",
        "@t1 --retune -1",
        "@t1 --humanize NaN",
        "@t1 --amount 101",
        "@t1 --key C --key D",
    ] {
        assert!(
            command(&mut ctx, &format!("vocal tune {bad}"))
                .await
                .is_err(),
            "{bad}"
        );
    }
    assert_eq!(ctx.session.change_key(), before);
    ctx.session
        .document_mut()
        .execute(Command::SetTrackFreeze {
            track: ctx.refs.track("@t1")?,
            freeze: Some(cadenza_model::Freeze {
                file: dir.path().join("frozen.wav"),
                source: None,
            }),
        })?;
    let frozen = ctx.session.change_key();
    assert!(command(&mut ctx, "vocal tune @t1").await.is_err());
    assert_eq!(ctx.session.change_key(), frozen);
    Ok(())
}

#[tokio::test]
async fn live_mode_is_static_but_old_automation_can_be_cleared() -> Result<()> {
    let (_dir, mut ctx) = context();
    command(&mut ctx, "track add Vocal").await?;
    command(&mut ctx, "vocal tune @t1 --live on").await?;
    let info = command(&mut ctx, "inspect @f1 --params live --all").await?;
    assert_eq!(info["params"][0]["value"], 1.0);
    assert_eq!(info["params"][0]["automatable"], false);
    assert!(
        command(&mut ctx, "automation set @f1 live --point 0,0")
            .await
            .is_err()
    );
    ctx.session.document_mut().execute(Command::SetAutomation {
        address: cadenza_core::ParamAddress::device(
            Some(ctx.refs.track("@t1")?),
            ctx.refs.device("@f1")?,
            "live",
        ),
        points: vec![cadenza_model::AutomationPoint::new(
            cadenza_core::Tick(0),
            0.0,
        )],
    })?;
    command(&mut ctx, "automation clear @f1 live").await?;
    assert!(ctx.project().automation.is_empty());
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
