use deadsync_song_lua::{SongLuaCompileContext, compile_song_lua};
use std::fs;

#[test]
fn chart_local_skin_and_intro_survive_foreground_scheduling() {
    let song = std::env::temp_dir().join(format!("deadsync-intro-{}", std::process::id()));
    fs::create_dir(&song).unwrap();
    for name in ["local-skin", "song-skin"] {
        let skin = song.join(name);
        fs::create_dir(&skin).unwrap();
        fs::write(skin.join("metrics.ini"), "[Global]\n").unwrap();
    }
    let entry = song.join("default.lua");
    fs::write(&entry, "return Def.ActorFrame{LoadActor('intro.lua')}").unwrap();
    // VANITY ANGEL sets Preferred at load time and drives the intro with
    // negative beat messages, while the SSC schedules the foreground at 0.
    fs::write(
        song.join("intro.lua"),
        r#"
assert(rawget(_G, "__songlua_script_dir"))
for pn=0,1 do
    local ps = GAMESTATE:GetPlayerState(pn)
    local song = ps:GetPlayerOptions("ModsLevel_Song")
    local before = song:NoteSkin()
    local _, accepted = ps:GetPlayerOptions("ModsLevel_Preferred"):NoteSkin("local-skin")
    assert(accepted and song:NoteSkin() == before)
    if pn == 1 then song:NoteSkin("song-skin") end
end
local screen = SCREENMAN:GetTopScreen()
screen:SetMinSecondsToMusic(6.01)
screen:GetChild("In"):visible(false)
prefix_globals = {actions={{-13, "Card", true}, {-3.5, "Ready", true}}}
return Def.ActorFrame{
    OnCommand=function(self) self:sleep(3) end,
    Def.Quad{
        CardMessageCommand=function(self) self:x(42) end,
        ReadyMessageCommand=function(self) self:visible(false) end,
    },
}
"#,
    )
    .unwrap();
    let mut context = SongLuaCompileContext::new(&song, "Intro");
    context.song_timing_bpms = vec![(0., 140.)];
    context.music_length_seconds = 4.;
    context.layer_start_beats = vec![0.];
    let compile = |context: &SongLuaCompileContext| {
        compile_song_lua::<(), (), _>(
            &entry,
            context,
            Default::default(),
            |_, _, _| Ok(Default::default()),
            |_| None,
            |_, _| None,
        )
        .unwrap()
    };
    let baked = compile(&context);
    assert_eq!(
        baked.startup.noteskins,
        [Some("local-skin".into()), Some("song-skin".into())]
    );
    assert!(baked.startup.hide_in);
    assert_eq!(baked.startup.min_seconds_to_music, Some(6.01));
    let window = baked.foreground_beats.unwrap();
    assert!((*window.start() + 6.01 * 140. / 60.).abs() < 0.0001);
    assert_eq!(*window.end(), 7.);
    for name in ["Card", "Ready"] {
        let event = baked.messages.iter().find(|m| m.message == name).unwrap();
        assert!(window.contains(&event.beat));
    }

    context.song_music_rate = 1.25;
    let timing = deadsync_rules::timing::TimingData::from_segments(
        0.125,
        0.,
        &deadsync_rules::timing::TimingSegments {
            bpms: context.song_timing_bpms.clone(),
            ..Default::default()
        },
        &[],
    );
    let start = timing
        .get_song_position(-6.01 * context.song_music_rate)
        .beat;
    context.song_timing = Some(timing);
    assert_eq!(*compile(&context).foreground_beats.unwrap().start(), start);

    context.layer_start_beats = vec![4.];
    context.players[1].enabled = false;
    let delayed = compile(&context);
    assert_eq!(*delayed.foreground_beats.unwrap().start(), 4.);
    assert_eq!(delayed.startup.noteskins, [Some("local-skin".into()), None]);
    context.layer_start_beats = vec![0.];
    fs::write(
        &entry,
        r#"
SCREENMAN:GetTopScreen():SetMinSecondsToMusic(6.01)
prefix_globals = {actions={{-13, "Unrelated", true}}}
return Def.Quad{}
"#,
    )
    .unwrap();
    let ordinary = compile(&context);
    assert_eq!(*ordinary.foreground_beats.unwrap().start(), 0.);
    assert_eq!(ordinary.startup.noteskins, [None, None]);
    fs::remove_dir_all(song).unwrap();
}
