use cave::{Cave, Move, State};

#[test]
fn digs_and_collects() {
    let mut cave = Cave::parse("#####\n#@:*#\n#E###\n#####").unwrap();
    assert_eq!(cave.gems_left(), 1);
    cave.step(Move::Right);
    cave.step(Move::Right);
    assert_eq!(cave.gems_left(), 0);
    assert_eq!(cave.to_string(), "#####\n#  @#\n#E###\n#####");
}

#[test]
fn pushes_a_rock() {
    let mut cave = Cave::parse("######\n#@o E#\n######").unwrap();
    cave.step(Move::Right);
    assert_eq!(cave.to_string(), "######\n# @oE#\n######");
}

#[test]
fn a_rock_falls_one_cell_a_step() {
    let mut cave = Cave::parse("#o##\n# ##\n# @E\n####").unwrap();
    cave.step(Move::Wait);
    assert_eq!(cave.to_string(), "# ##\n#o##\n# @E\n####");
}

#[test]
fn a_rock_at_rest_does_not_hurt() {
    let mut cave = Cave::parse("#o##\n#@E#\n####").unwrap();
    assert_eq!(cave.step(Move::Wait), State::Playing);
}
