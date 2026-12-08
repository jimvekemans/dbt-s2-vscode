//! How a run ends. Commands return an `Exit`; only `main` turns it into a code.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Done,
    /// An error, or a finding the caller asked to fail on.
    NotDone,
    Usage,
    CannotConnect,
    /// Ctrl-C.
    Interrupted,
}

impl Exit {
    #[cfg(test)]
    pub const ALL: [Exit; 5] = [
        Exit::Done,
        Exit::NotDone,
        Exit::Usage,
        Exit::CannotConnect,
        Exit::Interrupted,
    ];

    pub fn code(self) -> u8 {
        match self {
            Exit::Done => 0,
            Exit::NotDone => 1,
            Exit::Usage => 2,
            Exit::CannotConnect => 3,
            Exit::Interrupted => 130,
        }
    }

    /// Prints what clap has to say (the help, the version, or why the command line is
    /// wrong) where clap says it. Only the last is a usage error.
    pub fn tell_usage(error: clap::Error) -> Exit {
        let _ = error.print();
        match error.use_stderr() {
            true => Exit::Usage,
            false => Exit::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_end_has_its_own_code() {
        let codes = Exit::ALL.map(Exit::code);
        assert_eq!(codes, [0, 1, 2, 3, 130]);
    }
}
