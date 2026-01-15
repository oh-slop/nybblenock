//! Test file format parser.
//!
//! Tests are separated by blank lines. Each test has three sections:
//! 1. Input noun
//! 2. Nybble Nock program
//! 3. Expected output (noun or `! error`)
//!
//! Off-side rule: unindented line starts new section, indented continues.

use crate::arena::Arena;
use crate::asm;
use crate::parse;
use crate::vm::Vm;

#[derive(Debug)]
pub struct TestCase {
    pub input: String,
    pub code: String,
    pub expected: Expected,
    pub line_num: usize,
}

#[derive(Debug, Clone)]
pub enum Expected {
    Noun(String),
    Error(String),
}

/// Parse test file into test cases.
pub fn parse_tests(content: &str) -> Vec<TestCase> {
    let mut tests = Vec::new();
    let lines: Vec<(usize, &str)> = content
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l))
        .collect();
    
    let mut i = 0;
    while i < lines.len() {
        // Skip blank lines and comments
        while i < lines.len() {
            let (_, line) = lines[i];
            if line.trim().is_empty() || line.starts_with('#') {
                i += 1;
            } else {
                break;
            }
        }
        
        if i >= lines.len() {
            break;
        }
        
        let start_line = lines[i].0;
        
        // Read three sections
        let input = read_section(&lines, &mut i);
        let code = read_section(&lines, &mut i);
        let output = read_section(&lines, &mut i);
        
        if input.is_empty() || code.is_empty() || output.is_empty() {
            continue;
        }
        
        let expected = if output.starts_with('!') {
            Expected::Error(output[1..].trim_start().to_string())
        } else {
            Expected::Noun(output)
        };
        
        tests.push(TestCase {
            input,
            code,
            expected,
            line_num: start_line,
        });
    }
    
    tests
}

fn read_section(lines: &[(usize, &str)], i: &mut usize) -> String {
    if *i >= lines.len() {
        return String::new();
    }
    
    let mut result = String::new();
    
    // First line (unindented)
    let (_, first) = lines[*i];
    if first.starts_with(' ') || first.trim().is_empty() {
        return String::new();
    }
    result.push_str(first);
    *i += 1;
    
    // Continuation lines (indented)
    while *i < lines.len() {
        let (_, line) = lines[*i];
        if line.starts_with(' ') {
            result.push('\n');
            result.push_str(line);
            *i += 1;
        } else {
            break;
        }
    }
    
    result
}

#[derive(Debug)]
pub enum TestResult {
    Pass,
    Fail { expected: String, actual: String },
    AsmError(asm::AsmError),
    ParseError(parse::ParseError),
}

/// Run a single test case.
pub fn run_test(test: &TestCase) -> TestResult {
    // Parse input noun
    let arena = Arena::new();
    let input = match parse::parse(&arena, &test.input) {
        Ok(n) => n,
        Err(e) => return TestResult::ParseError(e),
    };
    
    // Track input for cleanup - parse returns owned nouns for cells
    let input_idx = input.arena_index();
    
    // Assemble code
    let asm_result = match asm::assemble(&arena, &test.code) {
        Ok(r) => r,
        Err(e) => return TestResult::AsmError(e),
    };
    
    // Run VM
    let mut vm = Vm::new(&arena, &asm_result.code, input);
    let result = vm.run();
    
    // Helper to clean up owned nouns
    fn cleanup(arena: &Arena, noun: crate::noun::Noun) {
        if let Some(idx) = noun.arena_index() {
            arena.dec_rc(idx);
        }
    }

    let test_result = match (&test.expected, result) {
        (Expected::Noun(expected_str), Ok(actual)) => {
            let actual_str = parse::pretty(&arena, actual);
            // Parse expected and compare
            let arena2 = Arena::new();
            match parse::parse(&arena2, expected_str) {
                Ok(expected_noun) => {
                    // Compare string representations for now
                    // (proper comparison would need shared arena)
                    let expected_pretty = expected_str.split_whitespace().collect::<Vec<_>>().join(" ");
                    let actual_pretty = actual_str.split_whitespace().collect::<Vec<_>>().join(" ");
                    cleanup(&arena, actual);
                    cleanup(&arena2, expected_noun);
                    if expected_pretty == actual_pretty {
                        TestResult::Pass
                    } else {
                        TestResult::Fail {
                            expected: expected_str.clone(),
                            actual: actual_str,
                        }
                    }
                }
                Err(e) => {
                    cleanup(&arena, actual);
                    TestResult::ParseError(e)
                }
            }
        }
        (Expected::Error(expected_err), Err(actual_err)) => {
            let actual_err_str = format!("{:?}", actual_err);
            if actual_err_str.contains(expected_err) || expected_err.contains(&actual_err_str) {
                TestResult::Pass
            } else {
                TestResult::Fail {
                    expected: format!("! {}", expected_err),
                    actual: format!("! {:?}", actual_err),
                }
            }
        }
        (Expected::Noun(expected), Err(actual_err)) => {
            TestResult::Fail {
                expected: expected.clone(),
                actual: format!("! {:?}", actual_err),
            }
        }
        (Expected::Error(expected), Ok(actual)) => {
            let actual_str = parse::pretty(&arena, actual);
            cleanup(&arena, actual);
            TestResult::Fail {
                expected: format!("! {}", expected),
                actual: actual_str,
            }
        }
    };
    
    // Clean up input (owned from parse)
    if let Some(idx) = input_idx {
        arena.dec_rc(idx);
    }
    
    test_result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple() {
        let content = r#"
5
+
6

99
[ ]=
0
"#;
        let tests = parse_tests(content);
        assert_eq!(tests.len(), 2);
        assert_eq!(tests[0].input, "5");
        assert_eq!(tests[0].code, "+");
        assert!(matches!(tests[0].expected, Expected::Noun(ref s) if s == "6"));
    }

    #[test]
    fn test_parse_multiline() {
        let content = r#"
[1
 2]
/2
1
"#;
        let tests = parse_tests(content);
        assert_eq!(tests.len(), 1);
        assert_eq!(tests[0].input, "[1\n 2]");
    }

    #[test]
    fn test_parse_error() {
        let content = r#"
[1 2]
+
! AtomExpected
"#;
        let tests = parse_tests(content);
        assert_eq!(tests.len(), 1);
        assert!(matches!(tests[0].expected, Expected::Error(_)));
    }

    #[test]
    fn test_run_simple() {
        let test = TestCase {
            input: "5".to_string(),
            code: "+".to_string(),
            expected: Expected::Noun("6".to_string()),
            line_num: 1,
        };
        assert!(matches!(run_test(&test), TestResult::Pass));
    }

    #[test]
    fn test_run_error() {
        let test = TestCase {
            input: "[1 2]".to_string(),
            code: "+".to_string(),
            expected: Expected::Error("AtomExpected".to_string()),
            line_num: 1,
        };
        assert!(matches!(run_test(&test), TestResult::Pass));
    }
}
