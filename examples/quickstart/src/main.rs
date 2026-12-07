use std::process::ExitCode;
use std::time::Duration;

use ganzir::ExitReason;
use ganzir_run::InstanceId;

#[allow(
    clippy::print_stdout,
    reason = "printing the run's result is what this example does"
)]
fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let instance = InstanceId::random()?;
    let result = quickstart::run_tokio(instance, Duration::from_millis(1_250))?;
    println!("{result}");
    Ok(if result.exit == ExitReason::Clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
