use cave::{Cave, Move, State, replay};

fn way(letter: char) -> Move {
    match letter {
        'U' => Move::Up,
        'D' => Move::Down,
        'L' => Move::Left,
        'R' => Move::Right,
        _ => Move::Wait,
    }
}

/// Plays `moves` one by one and compares the map after each, with rows separated by `/`.
fn play(start: &str, moves: &str, after: &[&str]) -> State {
    let mut cave = Cave::parse(&start.replace('/', "\n")).expect("a right map");
    assert_eq!(moves.len(), after.len());
    for (n, (letter, want)) in moves.chars().zip(after).enumerate() {
        let said = cave.step(way(letter));
        assert_eq!(
            cave.to_string().replace('\n', "/"),
            *want,
            "after step {} of {moves}",
            n + 1
        );
        assert_eq!(said, cave.state());
    }
    cave.state()
}

#[test]
fn maps() {
    for wrong in [
        "", "###", "@", "E", "@@E", "@EE", "@E?", "@E\n\t", "@E\r\n##",
    ] {
        assert!(Cave::parse(wrong).is_err(), "{wrong:?}");
    }
    let show = |map: &str| Cave::parse(map).expect("a right map").to_string();
    assert_eq!(show("@E"), "@E");
    assert_eq!(show("@E\n"), "@E");
    assert_eq!(show("@\n\n  E"), "@##\n###\n  E");
    assert_eq!(show("@E\n\n"), "@E\n##");
}

#[test]
fn the_edge_is_a_wall() {
    assert_eq!(play("@#/#E", "ULDR", &["@#/#E"; 4]), State::Playing);
    assert_eq!(play("E#/#@", "RDUL", &["E#/#@"; 4]), State::Playing);
}

#[test]
fn leaving() {
    assert_eq!(play("@E*#", "RR", &["@E*#", "@E*#"]), State::Playing);
    assert_eq!(play("*@E#", "LRR", &["@ E#", " @E#", "  @#"]), State::Won);
    // Nothing falls in the last step, and none is played after it.
    assert_eq!(play("#o#/@E#/# #", "RWL", &["#o#/ @#/# #"; 3]), State::Won);
}

#[test]
fn pushing() {
    assert_eq!(play("@oE", "R", &["@oE"]), State::Playing);
    play("@oo  E", "R", &["@oo  E"]);
    play("@o:  E", "R", &["@o:  E"]);
    play("E  o@", "LLL", &["E o@ ", "Eo@  ", "Eo@  "]);
    play("o/@/E", "U", &["o/@/E"]);
    play("@/o/ /E", "D", &["@/ /o/E"]);
    // Pushed over an edge, it falls in the same step but cannot be pushed on from there.
    play(
        "@o  E/## ##/## ##",
        "RR",
        &[" @  E/##o##/## ##", "  @ E/## ##/##o##"],
    );
}

#[test]
fn falling_rocks_are_not_pushed() {
    // It has fallen beside the player, onto the ground, and still counts as falling.
    play(
        "# o ##/#   ##/#@  E#/######",
        "WWRR",
        &[
            "#   ##/# o ##/#@  E#/######",
            "#   ##/#   ##/#@o E#/######",
            "#   ##/#   ##/#@o E#/######",
            "#   ##/#   ##/# @oE#/######",
        ],
    );
}

#[test]
fn being_hit() {
    // One free step under it, then it hits.
    assert_eq!(
        play(
            "#o#/# #/#@#/#E#",
            "WWW",
            &["# #/#o#/#@#/#E#", "# #/#o#/#X#/#E#", "# #/#o#/#X#/#E#"]
        ),
        State::Lost
    );
    assert_eq!(
        play("#*#/#@#/#E#", "WW", &["#*#/#@#/#E#"; 2]),
        State::Playing
    );
    // Digging down under a stone: it follows and never catches up until the player stops.
    assert_eq!(
        play(
            "#o#/#@#/#:#/#:#/#E#/#*#",
            "DDDW",
            &[
                "# #/#o#/#@#/#:#/#E#/#*#",
                "# #/# #/#o#/#@#/#E#/#*#",
                "# #/# #/#o#/#X#/#E#/#*#",
                "# #/# #/#o#/#X#/#E#/#*#",
            ]
        ),
        State::Lost
    );
    // The walk comes first: a gem right above is taken before it can hit.
    assert_eq!(
        play(
            "#*#/# #/#@#/#E#",
            "WU",
            &["# #/#*#/#@#/#E#", "# #/#@#/# #/#E#"]
        ),
        State::Playing
    );
}

#[test]
fn sliding() {
    play("# o #/# o #/#####/@E*##", "W", &["#   #/#oo #/#####/@E*##"]);
    play("#:o #/# o #/#####/@E*##", "W", &["#:  #/# oo#/#####/@E*##"]);
    play("# o #/#:o:#/#####/@E*##", "W", &["# o #/#:o:#/#####/@E*##"]);
    play("# * #/# * #/#####/@E ##", "W", &["#   #/#** #/#####/@E ##"]);
    // Not from walls or earth.
    play("# o #/# # #/#####/@E ##", "W", &["# o #/# # #/#####/@E ##"]);
    play("# o #/# : #/#####/@E ##", "W", &["# o #/# : #/#####/@E ##"]);
}

#[test]
fn order_of_turns() {
    // The lower one makes room for the upper one in the same step.
    play("o#/o#/ #/@E", "W", &[" #/o#/o#/@E"]);
    // Left before right: the left one takes the gap.
    play("o o#/o o#/####/@E##", "W", &["  o#/ooo#/####/@E##"]);
    play(
        "####/ooo#/o o#/####/@E##",
        "W",
        &["####/o o#/ooo#/####/@E##"],
    );
}

#[test]
fn replays() {
    assert_eq!(replay("@ E", "RR"), Ok((State::Won, 2)));
    assert_eq!(replay("@ E", "RRLLW"), Ok((State::Won, 2)));
    assert_eq!(replay("@ E", ""), Ok((State::Playing, 0)));
    assert_eq!(replay("@ E", "LL"), Ok((State::Playing, 2)));
    assert_eq!(replay("#o#\n# #\n#@#\n#E#", "WWWWW"), Ok((State::Lost, 2)));
    assert!(replay("@ E", "RRX").is_err());
    assert!(replay("@ E", "r").is_err());
    assert!(replay("@", "R").is_err());
}
