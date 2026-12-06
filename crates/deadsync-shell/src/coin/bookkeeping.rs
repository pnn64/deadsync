use deadlib_serialize::{
    json::{Encode, Writer},
    json_decode_struct, json_field,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bookkeeping {
    pub coins_inserted: u64,
    pub credits_spent: u64,
    pub plays_started: u64,
    pub stages_played: u64,
}

json_decode_struct!(impl<'de> Bookkeeping, "Bookkeeping", {
    coins_inserted: required => "coins_inserted",
    credits_spent: required => "credits_spent",
    plays_started: required => "plays_started",
    stages_played: required => "stages_played",
});

impl Encode for Bookkeeping {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("coins_inserted"), &self.coins_inserted);
            object.field_name(json_field!("credits_spent"), &self.credits_spent);
            object.field_name(json_field!("plays_started"), &self.plays_started);
            object.field_name(json_field!("stages_played"), &self.stages_played);
        });
    }
}
