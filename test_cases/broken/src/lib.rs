//! A library whose tests do not compile.

#[cfg(test)]
compile_error!("this test build must fail");
