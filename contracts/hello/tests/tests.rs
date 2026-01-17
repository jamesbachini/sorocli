#![cfg(test)]

extern crate std;

use soroban_sdk::{Env, String};

use crate::HelloWorld;

#[test]
fn returns_hello_world() {
    let env = Env::default();
    let result = HelloWorld::hello(env);
    assert_eq!(result, String::from_str(&Env::default(), "hello world"));
}
