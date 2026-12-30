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

#[derive(Debug, Clone)]
pub struct Cave {
    rows: Vec<Vec<char>>,
    player: (usize, usize),
    state: State,
}

impl Cave {
    pub fn parse(map: &str) -> Result<Self, String> {
        let rows: Vec<Vec<char>> = map.lines().map(|l| l.chars().collect()).collect();
        for (y, row) in rows.iter().enumerate() {
            if let Some(x) = row.iter().position(|c| *c == '@') {
                return Ok(Self {
                    rows,
                    player: (x, y),
                    state: State::Playing,
                });
            }
        }
        Err("there is no player".to_string())
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn gems_left(&self) -> usize {
        self.rows.iter().flatten().filter(|c| **c == '*').count()
    }

    pub fn step(&mut self, way: Move) -> State {
        let (x, y) = self.player;
        let (nx, ny) = match way {
            Move::Up => (x, y - 1),
            Move::Down => (x, y + 1),
            Move::Left => (x - 1, y),
            Move::Right => (x + 1, y),
            Move::Wait => (x, y),
        };
        match self.rows[ny][nx] {
            ' ' | ':' | '*' => {
                self.rows[y][x] = ' ';
                self.rows[ny][nx] = '@';
                self.player = (nx, ny);
            }
            'E' if self.gems_left() == 0 => self.state = State::Won,
            _ => {}
        }
        self.fall();
        self.state
    }

    fn fall(&mut self) {
        for y in 0..self.rows.len() - 1 {
            for x in 0..self.rows[y].len() {
                let stone = self.rows[y][x];
                if stone != 'o' && stone != '*' {
                    continue;
                }
                match self.rows[y + 1][x] {
                    ' ' => {
                        self.rows[y][x] = ' ';
                        self.rows[y + 1][x] = stone;
                    }
                    '@' => self.state = State::Lost,
                    _ => {}
                }
            }
        }
    }
}

impl fmt::Display for Cave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for row in &self.rows {
            writeln!(f, "{}", row.iter().collect::<String>())?;
        }
        Ok(())
    }
}

/// Plays `moves` and gives the state at the end and the number of steps.
pub fn replay(map: &str, moves: &str) -> Result<(State, usize), String> {
    let mut cave = Cave::parse(map)?;
    for letter in moves.chars() {
        cave.step(match letter {
            'U' => Move::Up,
            'D' => Move::Down,
            'L' => Move::Left,
            'R' => Move::Right,
            _ => Move::Wait,
        });
    }
    Ok((cave.state(), moves.len()))
}
