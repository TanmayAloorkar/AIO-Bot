//! Component and modal ids for the staff tools, prefix `st:`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarBtn { Reply, Anon, AddStaff, Transfer, Snippets, Close }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind { Available, Busy, Unavailable }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffPage { Home, Status, Standby, Handoff, Modmail, Settings }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKey { ModmailChannel, TicketCategory, StaffChannel, ModmailRoles, SubstaffRoles, StandbyRole }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleKey { Modmail, Appeals }

/// Member picks on the Staff → Modmail page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberAct { Block, Unblock, History }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffId {
    CardOpen(u32),
    CardClose(u32),
    CardBlock(u32),
    CardHistory(u32),
    Preserve(u32, bool),
    ViewTranscript(u32),
    Bar(BarBtn, u32),
    PickStaff(BarBtn, u32),
    PickSnippet(u32),
    FileMenu(u32, u16),
    FilePage(u32, u16),
    CloseTranscript(u32),
    AppealStart(u32),
    AppealPick,
    AppealModal(u32),
    Accept(u32),
    Deny(u32),
    DenyModal(u32),
    ReplyModal(u32, bool),
    StandbyEnd(i64),
    StandbyBlock(i64),
    StandbyExtend(i64),
    Status(StatusKind),
    StatusModal(StatusKind),
    HandoffAdd,
    HandoffModal,
    HandoffResolvePick,
    Panel(StaffPage),
    SettingsSelect(SettingKey),
    SettingsModal,
    Toggle(ToggleKey),
    StandbyStartModal,
    StandbyCommandsPick,
    StandbyRolePick,
    MemberPick(MemberAct),
    /// Button that opens the add-snippet pop-up, and the pop-up itself.
    SnippetAdd,
    SnippetRemovePick,
}

macro_rules! toks {
    ($t:ty { $($v:ident = $s:literal),* }) => {
        impl $t {
            fn tok(self) -> &'static str { match self { $(Self::$v => $s),* } }
            fn untok(s: &str) -> Option<Self> { match s { $($s => Some(Self::$v),)* _ => None } }
        }
    };
}
toks!(BarBtn { Reply = "r", Anon = "a", AddStaff = "s", Transfer = "t", Snippets = "n", Close = "c" });
toks!(StatusKind { Available = "a", Busy = "b", Unavailable = "u" });
toks!(StaffPage { Home = "h", Status = "s", Standby = "b", Handoff = "o", Modmail = "m", Settings = "g" });
toks!(SettingKey { ModmailChannel = "mc", TicketCategory = "tc", StaffChannel = "sc", ModmailRoles = "mr", SubstaffRoles = "sr", StandbyRole = "sb" });
toks!(ToggleKey { Modmail = "m", Appeals = "a" });
toks!(MemberAct { Block = "b", Unblock = "u", History = "h" });

fn flag(s: &str) -> Option<bool> {
    match s { "0" => Some(false), "1" => Some(true), _ => None }
}

impl StaffId {
    pub fn encode(&self) -> String {
        use StaffId::*;
        match self {
            CardOpen(t) => format!("st:co:{t}"),
            CardClose(t) => format!("st:cc:{t}"),
            CardBlock(t) => format!("st:cb:{t}"),
            CardHistory(t) => format!("st:ch:{t}"),
            Preserve(t, v) => format!("st:pv:{t}:{}", *v as u8),
            ViewTranscript(t) => format!("st:vt:{t}"),
            Bar(b, t) => format!("st:b:{}:{t}", b.tok()),
            PickStaff(b, t) => format!("st:ps:{}:{t}", b.tok()),
            PickSnippet(t) => format!("st:pn:{t}"),
            FileMenu(t, p) => format!("st:fm:{t}:{p}"),
            FilePage(t, p) => format!("st:fp:{t}:{p}"),
            CloseTranscript(t) => format!("st:ct:{t}"),
            AppealStart(c) => format!("st:as:{c}"),
            AppealPick => "st:ap".into(),
            AppealModal(c) => format!("st:am:{c}"),
            Accept(t) => format!("st:ac:{t}"),
            Deny(t) => format!("st:dn:{t}"),
            DenyModal(t) => format!("st:dm:{t}"),
            ReplyModal(t, a) => format!("st:rm:{t}:{}", *a as u8),
            StandbyEnd(s) => format!("st:se:{s}"),
            StandbyBlock(s) => format!("st:sk:{s}"),
            StandbyExtend(s) => format!("st:sx:{s}"),
            Status(k) => format!("st:s:{}", k.tok()),
            StatusModal(k) => format!("st:sm:{}", k.tok()),
            HandoffAdd => "st:ha".into(),
            HandoffModal => "st:hm".into(),
            HandoffResolvePick => "st:hr".into(),
            Panel(p) => format!("st:p:{}", p.tok()),
            SettingsSelect(k) => format!("st:ss:{}", k.tok()),
            SettingsModal => "st:sm2".into(),
            Toggle(k) => format!("st:tg:{}", k.tok()),
            StandbyStartModal => "st:sb".into(),
            StandbyCommandsPick => "st:sc".into(),
            StandbyRolePick => "st:sr".into(),
            MemberPick(a) => format!("st:mb:{}", a.tok()),
            SnippetAdd => "st:na".into(),
            SnippetRemovePick => "st:nr".into(),
        }
    }

    pub fn decode(id: &str) -> Option<Self> {
        use StaffId::*;
        let parts: Vec<&str> = id.strip_prefix("st:")?.split(':').collect();
        let u = |s: &str| s.parse::<u32>().ok();
        let i = |s: &str| s.parse::<i64>().ok();
        let p = |s: &str| s.parse::<u16>().ok();
        match parts.as_slice() {
            ["co", t] => u(t).map(CardOpen),
            ["cc", t] => u(t).map(CardClose),
            ["cb", t] => u(t).map(CardBlock),
            ["ch", t] => u(t).map(CardHistory),
            ["pv", t, v] => Some(Preserve(u(t)?, flag(v)?)),
            ["vt", t] => u(t).map(ViewTranscript),
            ["b", b, t] => Some(Bar(BarBtn::untok(b)?, u(t)?)),
            ["ps", b, t] => Some(PickStaff(BarBtn::untok(b)?, u(t)?)),
            ["pn", t] => u(t).map(PickSnippet),
            ["fm", t, n] => Some(FileMenu(u(t)?, p(n)?)),
            ["fp", t, n] => Some(FilePage(u(t)?, p(n)?)),
            ["ct", t] => u(t).map(CloseTranscript),
            ["as", c] => u(c).map(AppealStart),
            ["ap"] => Some(AppealPick),
            ["am", c] => u(c).map(AppealModal),
            ["ac", t] => u(t).map(Accept),
            ["dn", t] => u(t).map(Deny),
            ["dm", t] => u(t).map(DenyModal),
            ["rm", t, a] => Some(ReplyModal(u(t)?, flag(a)?)),
            ["se", s] => i(s).map(StandbyEnd),
            ["sk", s] => i(s).map(StandbyBlock),
            ["sx", s] => i(s).map(StandbyExtend),
            ["s", k] => StatusKind::untok(k).map(Status),
            ["sm", k] => StatusKind::untok(k).map(StatusModal),
            ["ha"] => Some(HandoffAdd),
            ["hm"] => Some(HandoffModal),
            ["hr"] => Some(HandoffResolvePick),
            ["p", g] => StaffPage::untok(g).map(Panel),
            ["ss", k] => SettingKey::untok(k).map(SettingsSelect),
            ["sm2"] => Some(SettingsModal),
            ["tg", k] => ToggleKey::untok(k).map(Toggle),
            ["sb"] => Some(StandbyStartModal),
            ["sc"] => Some(StandbyCommandsPick),
            ["sr"] => Some(StandbyRolePick),
            ["mb", a] => MemberAct::untok(a).map(MemberPick),
            ["na"] => Some(SnippetAdd),
            ["nr"] => Some(SnippetRemovePick),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StaffId::*;

    #[test]
    fn ids_roundtrip_and_len() {
        let bars = [BarBtn::Reply, BarBtn::Anon, BarBtn::AddStaff, BarBtn::Transfer, BarBtn::Snippets, BarBtn::Close];
        let kinds = [StatusKind::Available, StatusKind::Busy, StatusKind::Unavailable];
        let mut all = vec![
            CardOpen(u32::MAX), CardClose(1), CardBlock(2), CardHistory(3),
            Preserve(4, true), Preserve(4, false), ViewTranscript(5), PickSnippet(6),
            FileMenu(u32::MAX, u16::MAX), FilePage(7, 0), CloseTranscript(8),
            AppealStart(9), AppealPick, AppealModal(10), Accept(11), Deny(12), DenyModal(13),
            ReplyModal(14, true), ReplyModal(14, false),
            StandbyEnd(i64::MAX), StandbyBlock(i64::MIN), StandbyExtend(0),
            HandoffAdd, HandoffModal, HandoffResolvePick,
            SettingsModal, StandbyStartModal, StandbyCommandsPick, StandbyRolePick,
            Toggle(ToggleKey::Modmail), Toggle(ToggleKey::Appeals),
            MemberPick(MemberAct::Block), MemberPick(MemberAct::Unblock), MemberPick(MemberAct::History),
            SnippetAdd, SnippetRemovePick,
        ];
        for b in bars {
            all.push(Bar(b, u32::MAX));
            all.push(PickStaff(b, 1));
        }
        for k in kinds {
            all.push(Status(k));
            all.push(StatusModal(k));
        }
        for p in [StaffPage::Home, StaffPage::Status, StaffPage::Standby, StaffPage::Handoff, StaffPage::Modmail, StaffPage::Settings] {
            all.push(Panel(p));
        }
        for k in [SettingKey::ModmailChannel, SettingKey::TicketCategory, SettingKey::StaffChannel, SettingKey::ModmailRoles, SettingKey::SubstaffRoles, SettingKey::StandbyRole] {
            all.push(SettingsSelect(k));
        }
        for id in all {
            let s = id.encode();
            assert!(s.len() <= 100, "{s}");
            assert_eq!(StaffId::decode(&s), Some(id), "{s}");
        }
        assert_eq!(StaffId::decode("mp:h"), None);
        assert_eq!(StaffId::decode("st:zz"), None);
        assert_eq!(StaffId::decode("st:co:x"), None);
    }
}
