use std::env;
use std::fs;
use std::process::ExitCode;

use nybblenock::test_format::{parse_tests, run_test_with_trace, TestResult};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    
    if args.len() < 2 {
        eprintln!("Usage: {} <test-file.nn> ...", args[0]);
        eprintln!("       {} --repl", args[0]);
        return ExitCode::FAILURE;
    }
    
    if args[1] == "--repl" {
        return repl();
    }
    
    let trace = args.iter().any(|a| a == "--trace");
    let paths: Vec<&String> = args[1..].iter().filter(|a| *a != "--trace").collect();
    
    let mut total = 0;
    let mut passed = 0;
    let mut failed = 0;
    
    for path in paths {
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Error reading {}: {}", path, e);
                continue;
            }
        };
        
        let tests = parse_tests(&content);
        println!("Running {} tests from {}", tests.len(), path);
        
        for test in &tests {
            total += 1;
            match run_test_with_trace(test, trace) {
                TestResult::Pass => {
                    passed += 1;
                    println!("  ✓ line {}", test.line_num);
                }
                TestResult::Fail { expected, actual, trace: trace_log } => {
                    failed += 1;
                    println!("  ✗ line {}", test.line_num);
                    println!("    input: {}", test.input.replace('\n', "\\n"));
                    println!("    code:  {}", test.code.replace('\n', "\\n"));
                    println!("    expected: {}", expected);
                    println!("    actual:   {}", actual);
                    if let Some(log) = trace_log {
                        println!("    trace:");
                        for line in log {
                            println!("      {}", line);
                        }
                    }
                }
                TestResult::AsmError(e) => {
                    failed += 1;
                    println!("  ✗ line {} - asm error: {:?}", test.line_num, e);
                }
                TestResult::ParseError(e) => {
                    failed += 1;
                    println!("  ✗ line {} - parse error: {:?}", test.line_num, e);
                }
            }
        }
    }
    
    println!("\n{} passed, {} failed, {} total", passed, failed, total);
    
    if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn repl() -> ExitCode {
    use std::io::{self, BufRead, Write};
    use nybblenock::arena::Arena;
    use nybblenock::asm::assemble;
    use nybblenock::parse::{parse, pretty};
    use nybblenock::vm::Vm;
    
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    
    println!("Nybble Nock REPL");
    println!("Enter: subject, then code, then blank line to run");
    println!();
    
    loop {
        print!("subject> ");
        stdout.flush().unwrap();
        
        let mut subject_str = String::new();
        if stdin.lock().read_line(&mut subject_str).unwrap() == 0 {
            break;
        }
        let subject_str = subject_str.trim();
        if subject_str.is_empty() {
            continue;
        }
        
        print!("code> ");
        stdout.flush().unwrap();
        
        let mut code_str = String::new();
        if stdin.lock().read_line(&mut code_str).unwrap() == 0 {
            break;
        }
        let code_str = code_str.trim();
        
        // Parse and run
        let arena = Arena::new();
        let subject = match parse(&arena, subject_str) {
            Ok(n) => n,
            Err(e) => {
                println!("Parse error: {:?}", e);
                continue;
            }
        };
        
        let asm_result = match assemble(&arena, code_str) {
            Ok(r) => r,
            Err(e) => {
                println!("Asm error: {:?}", e);
                continue;
            }
        };
        
        let mut vm = Vm::new(&arena, &asm_result.code, subject);
        match vm.run() {
            Ok(result) => {
                println!("=> {}", pretty(&arena, result.noun()));
                // result (NounRef) drops here, dec_rc's automatically
            }
            Err(e) => println!("! {:?}", e),
        }
        println!();
    }
    
    ExitCode::SUCCESS
}
