//! Windows knows a container by its name alone, whoever makes it, and keeps the named objects of
//! one container in one folder of a session. That folder is the user's who started the first
//! program there, and Windows starts no program of another user in it. Two users share a session
//! when one runs a program as the other, so each user has a container of their own.

/// The name of this user's container.
pub fn name() -> std::io::Result<String> {
    dsx_base::user::current_user_sid().map(|user| name_for(&user))
}

/// The name of the container of the user `user` (a SID). Windows takes up to 64 characters.
pub fn name_for(user: &str) -> String {
    format!("dsl.{user}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_process::contain::Container;

    #[test]
    fn x_fr11_each_user_has_a_container_of_their_own() {
        let users = [
            "S-1-5-21-4294967295-4294967295-4294967295-4294967294",
            "S-1-5-21-4294967295-4294967295-4294967295-4294967295",
        ];
        let names = users.map(name_for);
        for name in &names {
            assert!(name.len() <= 64, "Windows refuses the name {name}");
        }
        let [one, other] = names.map(|name| Container::identity(&name).unwrap());
        assert_ne!(one, other);
        let own = dsx_base::user::current_user_sid().unwrap();
        assert_eq!(name().unwrap(), name_for(&own));
    }
}
