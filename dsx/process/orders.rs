//! What the service that started a guest's kernel has it do while it runs. Each order is one line on
//! the input of the kernel's program, which the service holds the other end of: nothing else is
//! kept for it, and the kernel's process wakes only when one comes.

use crate::priority::Speed;

pub use crate::exit_code as code;

/// One order, and the line that says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// The guest's programs rest, each where it is, until [`Order::GoOn`].
    Rest,
    GoOn,
    /// No process of the guest holds a page of a file that it only reads, until it touches it
    /// again, and the kernel's process gives back what it does not use.
    LetGo,
    /// The guest works this fast from now on.
    Work(Speed),
    /// The guest shuts itself down, as at the end of the input with `--power-button`, but with the
    /// input there for [`Order::End`].
    PowerOff,
    /// The kernel writes what it holds to its disks and powers off by itself, as the guest did not.
    End,
}

impl Order {
    /// The line, with its end.
    pub fn line(self) -> String {
        match self {
            Order::Rest => "rest\n".to_owned(),
            Order::GoOn => "go on\n".to_owned(),
            Order::LetGo => "let go\n".to_owned(),
            Order::Work(speed) => format!("work {}\n", speed.name()),
            Order::PowerOff => "power off\n".to_owned(),
            Order::End => "end\n".to_owned(),
        }
    }

    /// The order a line says, with its end or without.
    pub fn parse(line: &str) -> Option<Order> {
        match line.trim_end_matches(['\r', '\n']) {
            "rest" => Some(Order::Rest),
            "go on" => Some(Order::GoOn),
            "let go" => Some(Order::LetGo),
            "power off" => Some(Order::PowerOff),
            "end" => Some(Order::End),
            line => Speed::parse(line.strip_prefix("work ")?).map(Order::Work),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fr10_the_kernels_program_reads_the_orders_the_service_writes() {
        for order in [
            Order::Rest,
            Order::GoOn,
            Order::LetGo,
            Order::Work(Speed::Full),
            Order::Work(Speed::Usual),
            Order::Work(Speed::Frugal),
            Order::PowerOff,
            Order::End,
        ] {
            assert_eq!(Order::parse(&order.line()), Some(order));
            assert!(order.line().ends_with('\n'));
        }
        assert_eq!(Order::parse("work hard"), None);
        assert_eq!(Order::parse(""), None);
    }
}
