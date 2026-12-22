//! zonectl: talk to zoned from the command line.
//!
//!   zonectl status
//!   zonectl run <zone> <duration>   duration: 10m, 90s, 1h, or plain minutes
//!   zonectl stop
//!   zonectl reload                  re-read /data/sprinkler/programs.json
//!   zonectl log                     the run log, newest first
//!   zonectl rain <days>             skip scheduled runs for <days> days (0 = off)
//!   zonectl seasonal <percent>      scale program run times

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::exit;

use zoned::protocol::{Request, SOCKET};

const USAGE: &str = "usage: zonectl status | run <zone> <duration> | stop | reload | log | rain <days> | seasonal <percent>
  duration: 10m, 90s, 1h, or a plain number of minutes";

fn parse_duration(s: &str) -> Option<u64> {
    let (num, mult) = match s.chars().last()? {
        's' => (&s[..s.len() - 1], 1),
        'm' => (&s[..s.len() - 1], 60),
        'h' => (&s[..s.len() - 1], 3600),
        _ => (s, 60),
    };
    num.parse::<u64>().ok().map(|n| n * mult)
}

fn fail(msg: &str) -> ! {
    eprintln!("{msg}");
    exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let req = match args.as_slice() {
        [] | ["status"] => Request::Status,
        ["stop"] => Request::Stop,
        ["reload"] => Request::Reload,
        ["log"] => Request::History,
        ["rain", days] => Request::SetRainDelay {
            days: days.parse().unwrap_or_else(|_| fail(&format!("bad number of days {days:?}\n{USAGE}"))),
        },
        ["seasonal", pct] => Request::SetSeasonal {
            percent: pct.trim_end_matches('%').parse().unwrap_or_else(|_| fail(&format!("bad percent {pct:?}\n{USAGE}"))),
        },
        ["run", zone, dur] => Request::Run {
            zone: zone.parse().unwrap_or_else(|_| fail(&format!("bad zone {zone:?}\n{USAGE}"))),
            seconds: parse_duration(dur).unwrap_or_else(|| fail(&format!("bad duration {dur:?}\n{USAGE}"))),
        },
        _ => fail(USAGE),
    };

    let mut stream = UnixStream::connect(SOCKET)
        .unwrap_or_else(|e| fail(&format!("can't reach zoned at {SOCKET}: {e}")));
    let line = serde_json::to_string(&req).expect("request serializes");
    writeln!(stream, "{line}").unwrap_or_else(|e| fail(&format!("send: {e}")));
    let mut reply = String::new();
    BufReader::new(&stream)
        .read_line(&mut reply)
        .unwrap_or_else(|e| fail(&format!("receive: {e}")));

    let v: serde_json::Value =
        serde_json::from_str(&reply).unwrap_or_else(|e| fail(&format!("bad reply {reply:?}: {e}")));
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    if v["ok"] != true {
        exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::parse_duration;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90s"), Some(90));
        assert_eq!(parse_duration("10m"), Some(600));
        assert_eq!(parse_duration("1h"), Some(3600));
        assert_eq!(parse_duration("5"), Some(300));
        assert_eq!(parse_duration("m"), None);
        assert_eq!(parse_duration("ten"), None);
    }
}
