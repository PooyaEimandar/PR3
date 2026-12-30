//! The rules of a digging game. The README holds them.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Playing,
    Won,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Wall,
    Earth,
    Empty,
    Stone { gem: bool, falling: bool },
    Player,
    Exit,
}

#[derive(Debug, Clone)]
pub struct Cave {
    /// With a wall around the map, so every cell in it has neighbours.
    rows: Vec<Vec<Cell>>,
    player: (usize, usize),
    state: State,
}

impl Cave {
    pub fn parse(map: &str) -> Result<Self, String> {
        let map = map.strip_suffix('\n').unwrap_or(map);
        let width = map
            .split('\n')
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0)
            + 2;
        let mut rows = vec![vec![Cell::Wall; width]];
        for line in map.split('\n') {
            let mut row = vec![Cell::Wall];
            for sign in line.chars() {
                row.push(match sign {
                    '#' => Cell::Wall,
                    ':' => Cell::Earth,
                    ' ' => Cell::Empty,
                    'o' | '*' => Cell::Stone {
                        gem: sign == '*',
                        falling: false,
                    },
                    '@' => Cell::Player,
                    'E' => Cell::Exit,
                    _ => return Err(format!("unknown sign {sign:?}")),
                });
            }
            row.resize(width, Cell::Wall);
            rows.push(row);
        }
        rows.push(vec![Cell::Wall; width]);
        let find = |wanted: Cell| -> Vec<(usize, usize)> {
            let cells = rows.iter().enumerate();
            cells
                .flat_map(|(y, row)| row.iter().enumerate().map(move |(x, c)| (x, y, *c)))
                .filter(|(_, _, c)| *c == wanted)
                .map(|(x, y, _)| (x, y))
                .collect()
        };
        let [player] = find(Cell::Player)[..] else {
            return Err("a map has one player".to_string());
        };
        if find(Cell::Exit).len() != 1 {
            return Err("a map has one exit".to_string());
        }
        Ok(Self {
            rows,
            player,
            state: State::Playing,
        })
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn gems_left(&self) -> usize {
        let gem = |c: &&Cell| matches!(c, Cell::Stone { gem: true, .. });
        self.rows.iter().flatten().filter(gem).count()
    }

    pub fn step(&mut self, way: Move) -> State {
        if self.state == State::Playing {
            self.walk(way);
        }
        if self.state == State::Playing {
            self.fall();
        }
        self.state
    }

    fn walk(&mut self, way: Move) {
        let (x, y) = self.player;
        let (nx, ny) = match way {
            Move::Up => (x, y - 1),
            Move::Down => (x, y + 1),
            Move::Left => (x - 1, y),
            Move::Right => (x + 1, y),
            Move::Wait => return,
        };
        match self.rows[ny][nx] {
            Cell::Empty | Cell::Earth | Cell::Stone { gem: true, .. } => {}
            Cell::Stone { falling: false, .. } if ny == y => {
                let behind = if nx > x { nx + 1 } else { nx - 1 };
                if self.rows[y][behind] != Cell::Empty {
                    return;
                }
                self.rows[y][behind] = self.rows[ny][nx];
            }
            Cell::Exit if self.gems_left() == 0 => self.state = State::Won,
            _ => return,
        }
        self.rows[y][x] = Cell::Empty;
        self.rows[ny][nx] = Cell::Player;
        self.player = (nx, ny);
    }

    fn fall(&mut self) {
        for y in (1..self.rows.len() - 1).rev() {
            for x in 1..self.rows[y].len() - 1 {
                let Cell::Stone { gem, falling } = self.rows[y][x] else {
                    continue;
                };
                let empty = |x: usize, y: usize| self.rows[y][x] == Cell::Empty;
                let slides = |to: usize| empty(to, y) && empty(to, y + 1);
                let to = match self.rows[y + 1][x] {
                    Cell::Empty => Some(x),
                    Cell::Player if falling => {
                        self.state = State::Lost;
                        return;
                    }
                    Cell::Stone { .. } if slides(x - 1) => Some(x - 1),
                    Cell::Stone { .. } if slides(x + 1) => Some(x + 1),
                    _ => None,
                };
                if let Some(to) = to {
                    self.rows[y][x] = Cell::Empty;
                    self.rows[y + 1][to] = Cell::Stone { gem, falling: true };
                } else {
                    self.rows[y][x] = Cell::Stone {
                        gem,
                        falling: false,
                    };
                }
            }
        }
    }
}

impl fmt::Display for Cave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = &self.rows[1..self.rows.len() - 1];
        for (y, row) in inner.iter().enumerate() {
            if y > 0 {
                writeln!(f)?;
            }
            for cell in &row[1..row.len() - 1] {
                let sign = match cell {
                    Cell::Wall => '#',
                    Cell::Earth => ':',
                    Cell::Empty => ' ',
                    Cell::Stone { gem: true, .. } => '*',
                    Cell::Stone { .. } => 'o',
                    Cell::Player if self.state == State::Lost => 'X',
                    Cell::Player => '@',
                    Cell::Exit => 'E',
                };
                write!(f, "{sign}")?;
            }
        }
        Ok(())
    }
}

/// Plays `moves` and gives the state at the end and the number of steps.
pub fn replay(map: &str, moves: &str) -> Result<(State, usize), String> {
    let mut cave = Cave::parse(map)?;
    let mut steps = 0;
    for letter in moves.chars() {
        let way = match letter {
            'U' => Move::Up,
            'D' => Move::Down,
            'L' => Move::Left,
            'R' => Move::Right,
            'W' => Move::Wait,
            _ => return Err(format!("unknown move {letter:?}")),
        };
        if cave.state() == State::Playing {
            cave.step(way);
            steps += 1;
        }
    }
    Ok((cave.state(), steps))
}
