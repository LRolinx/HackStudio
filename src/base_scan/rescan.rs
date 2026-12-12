use super::{BasePath, Progress, ReadHandle, hack, open};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum DataType {
    Byte,
    Short,
    #[default]
    Int,
    Long,
    Float,
    Double,
}

impl DataType {
    pub const ALL: [Self; 6] = [
        Self::Byte,
        Self::Short,
        Self::Int,
        Self::Long,
        Self::Float,
        Self::Double,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Byte => "1 字节",
            Self::Short => "2 字节",
            Self::Int => "4 字节",
            Self::Long => "8 字节",
            Self::Float => "单浮点",
            Self::Double => "双浮点",
        }
    }

    fn width(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Short => 2,
            Self::Int | Self::Float => 4,
            Self::Long | Self::Double => 8,
        }
    }

    pub fn parse(self, text: &str) -> Result<Vec<u8>, String> {
        let text = text.trim();
        let error = || format!("请输入有效的{}数值", self.label());
        match self {
            Self::Float => Ok(text
                .parse::<f32>()
                .map_err(|_| error())?
                .to_le_bytes()
                .to_vec()),
            Self::Double => Ok(text
                .parse::<f64>()
                .map_err(|_| error())?
                .to_le_bytes()
                .to_vec()),
            _ => {
                let n = if let Some(hex) =
                    text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
                {
                    i128::from_str_radix(hex, 16)
                } else {
                    text.parse::<i128>()
                }
                .map_err(|_| error())?;
                let bits = self.width() * 8;
                if !(-(1i128 << (bits - 1))..(1i128 << bits)).contains(&n) {
                    return Err(error());
                }
                Ok(n.to_le_bytes()[..self.width()].to_vec())
            }
        }
    }

    fn is_zero(self, data: &[u8]) -> bool {
        match self {
            Self::Float => f32::from_le_bytes(data.try_into().unwrap()) == 0.,
            Self::Double => f64::from_le_bytes(data.try_into().unwrap()) == 0.,
            _ => data.iter().all(|&byte| byte == 0),
        }
    }

    fn display(self, data: &[u8]) -> String {
        match self {
            Self::Byte => (data[0] as i8).to_string(),
            Self::Short => i16::from_le_bytes(data.try_into().unwrap()).to_string(),
            Self::Int => i32::from_le_bytes(data.try_into().unwrap()).to_string(),
            Self::Long => i64::from_le_bytes(data.try_into().unwrap()).to_string(),
            Self::Float => f32::from_le_bytes(data.try_into().unwrap()).to_string(),
            Self::Double => f64::from_le_bytes(data.try_into().unwrap()).to_string(),
        }
    }
}

#[derive(Clone)]
pub enum Criterion {
    Address(usize),
    Value(Vec<u8>),
    Readable { exclude_zero: bool },
    Unreadable,
}

#[derive(Clone)]
pub struct Filter {
    pub criterion: Criterion,
    pub kind: DataType,
    pub root_range: Option<(usize, usize)>,
    pub prefix: Vec<usize>,
    pub suffix: Vec<usize>,
}

struct Reader {
    handle: ReadHandle,
    modules: HashMap<String, hack::ModuleInfo>,
}

impl Reader {
    fn new(pid: u32) -> Result<Self, String> {
        let handle = open(pid)?;
        let modules = hack::enumerate_modules(pid);
        if modules.is_empty() {
            return Err("无法获取进程模块列表".into());
        }
        Ok(Self {
            handle,
            modules: modules
                .into_iter()
                .map(|m| (m.name.to_ascii_lowercase(), m))
                .collect(),
        })
    }

    fn module(&self, path: &BasePath) -> Option<usize> {
        let m = self.modules.get(&path.module.to_ascii_lowercase())?;
        (path.rva < m.size).then_some(m.base)
    }

    fn read(&self, path: &BasePath, width: usize) -> Option<(usize, Vec<u8>)> {
        let address = path.resolve(self.handle.0, self.module(path)?).ok()?;
        let data = hack::read_process_bytes(self.handle.0, address, width).ok()?;
        Some((address, data))
    }

    fn matches(&self, path: &BasePath, filter: &Filter) -> bool {
        if !path.offsets.starts_with(&filter.prefix) || !path.offsets.ends_with(&filter.suffix) {
            return false;
        }
        if let Some((min, max)) = filter.root_range {
            let Some(root) = self.module(path).and_then(|base| path.root(base).ok()) else {
                return false;
            };
            if !(min..=max).contains(&root) {
                return false;
            }
        }
        match &filter.criterion {
            Criterion::Address(target) => {
                self.read(path, 1).is_some_and(|(addr, _)| addr == *target)
            }
            Criterion::Value(value) => self
                .read(path, filter.kind.width())
                .is_some_and(|(_, current)| current == *value),
            Criterion::Readable { exclude_zero } => self
                .read(path, filter.kind.width())
                .is_some_and(|(_, data)| !exclude_zero || !filter.kind.is_zero(&data)),
            Criterion::Unreadable => self.read(path, filter.kind.width()).is_none(),
        }
    }
}

pub fn samples(
    pid: u32,
    paths: &[BasePath],
    kind: DataType,
) -> Result<Vec<Option<(usize, String)>>, String> {
    let reader = Reader::new(pid)?;
    Ok(paths
        .iter()
        .map(|p| {
            reader
                .read(p, kind.width())
                .map(|(addr, bytes)| (addr, kind.display(&bytes)))
        })
        .collect())
}

pub fn rescan(
    pid: u32,
    paths: &[BasePath],
    filter: &Filter,
    progress: &Progress,
) -> Result<Vec<BasePath>, String> {
    progress.check()?;
    let reader = Reader::new(pid)?;
    let mut kept = Vec::new();
    for path in paths {
        progress.check()?;
        if reader.matches(path, filter) {
            kept.push(path.clone());
        }
        progress.scanned.fetch_add(1, Ordering::Relaxed);
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::DataType;
    #[test]
    fn zero_filter_handles_signed_zero_and_preserves_tiny_values() {
        for kind in DataType::ALL {
            assert!(kind.is_zero(&kind.parse("0").unwrap()));
            assert!(!kind.is_zero(&kind.parse("-1").unwrap()));
        }
        assert!(DataType::Float.is_zero(&(-0f32).to_le_bytes()));
        assert!(DataType::Double.is_zero(&(-0f64).to_le_bytes()));
        assert!(!DataType::Float.is_zero(&1u32.to_le_bytes()));
    }
    #[test]
    fn integer_and_float_filters_match_the_displayed_bytes() {
        for (kind, shown) in [
            (DataType::Byte, "-128"),
            (DataType::Short, "-257"),
            (DataType::Int, "-986925135"),
            (DataType::Long, "-9223372036854775808"),
            (DataType::Float, "1.25"),
            (DataType::Double, "-0.0625"),
        ] {
            let bytes = kind.parse(shown).unwrap();
            assert_eq!(kind.display(&bytes), shown);
        }
        assert_eq!(
            DataType::Int.parse("0xFFFFFFFF").unwrap(),
            DataType::Int.parse("-1").unwrap()
        );
        assert!(DataType::Byte.parse("256").is_err());
        assert!(DataType::Byte.parse("-129").is_err());
    }
}
