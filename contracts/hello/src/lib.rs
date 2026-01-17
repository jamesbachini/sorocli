#![no_std]

use soroban_sdk::{contract, contractimpl, Env, String};

#[contract]
pub struct HelloWorld;

#[contractimpl]
impl HelloWorld {
    pub fn hello(_env: Env) -> String {
        String::from_str(&_env, "hello world")
    }
}
