//! Pure registration identity selection.
#![forbid(unsafe_code)]

pub fn registration_client(registered: String, returned: String) -> Result<String, String> {
    Ok(if !registered.is_empty() {
        if !returned.is_empty() && returned != registered {
            String::new()
        } else {
            registered
        }
    } else if returned == "dynamic_agent_client" {
        String::new()
    } else {
        returned
    })
}
