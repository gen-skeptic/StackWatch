//! Stack Watch: a single binary that will run as the web, worker and agents
//! roles. This is the minimal skeleton that gives CI something to build.

fn banner() -> String {
    format!("stackwatch {}", env!("CARGO_PKG_VERSION"))
}

fn main() {
    println!("{}", banner());
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary() {
        assert!(banner().starts_with("PLANTED-FAILURE"));
    }
}
