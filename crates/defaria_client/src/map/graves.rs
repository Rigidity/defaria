//! The player's gravestones on the planet, as the server says where they
//! are (`ServerMessage::Graves`): each is a waypoint made by itself, which
//! shows as theirs do ([`super::markers`]) and goes once it's emptied. The
//! player can't change them, and they aren't saved here.

use bevy::prelude::*;
use defaria_core::net::ServerMessage;

use crate::net::FromServer;

/// Where the player's gravestones are.
#[derive(Resource, Debug, Default, PartialEq, Eq)]
pub struct Graves(pub Vec<IVec3>);

/// Takes in where they are: the server says so on every planet the player
/// comes to, if only that there are none. It says so before it says which
/// planet that is, so hearing of a planet doesn't clear them.
pub fn note_graves(mut messages: MessageReader<FromServer>, mut graves: ResMut<Graves>) {
    for FromServer(message) in messages.read() {
        if let ServerMessage::Graves(theirs) = message {
            graves.set_if_neq(Graves(theirs.clone()));
        }
    }
}
