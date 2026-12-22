use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Uuid);

        impl $name {
            /// A fresh UUID v7.
            pub fn generate() -> Self {
                Self(Uuid::now_v7())
            }

            pub fn as_uuid(&self) -> &Uuid {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.hyphenated().fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

uuid_id!(
    /// The logical service: created once with the profile (design §3-10).
    ServiceId
);

uuid_id!(
    /// A tag placed on an equipment (#315 T1).
    TagId
);

uuid_id!(
    /// One run of the core: created at every start (design §3-10).
    InstanceId
);

uuid_id!(
    /// A terminal registered with the server (design §3-6, S9b-3).
    TerminalId
);

uuid_id!(
    /// One write relayed by the server (S9b-5a, design §6).
    RelayId
);

uuid_id!(
    /// One pairing request of a terminal (段階 3, design §5.4.3). Not a
    /// secret: the server's terminal shows it and the log records it.
    PairingId
);

uuid_id!(
    /// One applied set of the alarm translations (#607 L5b): a new one at
    /// every apply, never a counter, so a lost file cannot make one id name
    /// two sets.
    AlarmTextsId
);

uuid_id!(
    /// One saved setting of the alarm server connection (URL, fingerprint,
    /// read key): a new one at every save (#480 P6b-1b, design §3.3).
    AlarmConnectionId
);
