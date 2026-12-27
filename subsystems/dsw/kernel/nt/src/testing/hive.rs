//! A hive of the tests' own.

/// A key with its values and the keys below it.
pub struct Key {
    pub name: &'static str,
    pub values: Vec<(&'static str, Value)>,
    pub keys: Vec<Key>,
}

pub enum Value {
    Text(&'static str),
    Number(u32),
}

/// Puts a cell behind the others, and gives its place.
fn cell(cells: &mut Vec<u8>, bytes: &[u8]) -> u32 {
    let at = cells.len() as u32;
    let len = (bytes.len() + 4).next_multiple_of(8);
    cells.extend((-(len as i32)).to_le_bytes());
    cells.extend(bytes);
    cells.resize(at as usize + len, 0);
    at
}

fn put(bytes: &mut [u8], at: usize, word: u32) {
    bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn value(cells: &mut Vec<u8>, name: &str, value: &Value) -> u32 {
    let (kind, len, at) = match value {
        // A number is in the place of where it would be.
        Value::Number(number) => (4, 4 | 1 << 31, *number),
        Value::Text(text) => {
            let units = text.encode_utf16().chain([0]);
            let bytes: Vec<u8> = units.flat_map(u16::to_le_bytes).collect();
            (1, bytes.len() as u32, cell(cells, &bytes))
        }
    };
    let mut bytes = vec![0; 20];
    bytes[..2].copy_from_slice(b"vk");
    bytes[2..4].copy_from_slice(&(name.len() as u16).to_le_bytes());
    put(&mut bytes, 4, len);
    put(&mut bytes, 8, at);
    put(&mut bytes, 12, kind);
    bytes[16] = 1;
    bytes.extend(name.as_bytes());
    cell(cells, &bytes)
}

fn key(cells: &mut Vec<u8>, it: &Key) -> u32 {
    let keys: Vec<u32> = it.keys.iter().map(|below| key(cells, below)).collect();
    let values: Vec<u32> = (it.values.iter())
        .map(|(name, one)| value(cells, name, one))
        .collect();
    let mut bytes = vec![0; 0x4C];
    bytes[..4].copy_from_slice(&[b'n', b'k', 0x20, 0]);
    put(&mut bytes, 0x14, keys.len() as u32);
    put(&mut bytes, 0x24, values.len() as u32);
    if !keys.is_empty() {
        // Two lists of one half each, behind a list of lists.
        let lists: Vec<u32> = keys
            .chunks(keys.len().div_ceil(2))
            .map(|part| {
                let mut list = [&b"lh"[..], &(part.len() as u16).to_le_bytes()].concat();
                list.extend(part.iter().flat_map(|at| words(&[*at, 0])));
                cell(cells, &list)
            })
            .collect();
        let mut list = [&b"ri"[..], &(lists.len() as u16).to_le_bytes()].concat();
        list.extend(words(&lists));
        put(&mut bytes, 0x1C, cell(cells, &list));
    }
    if !values.is_empty() {
        put(&mut bytes, 0x28, cell(cells, &words(&values)));
    }
    bytes[0x48..0x4A].copy_from_slice(&(it.name.len() as u16).to_le_bytes());
    bytes.extend(it.name.as_bytes());
    cell(cells, &bytes)
}

/// The file of the hive whose first key is `root`.
pub fn file(root: &Key) -> Vec<u8> {
    let mut cells = vec![0; 0x20];
    let at = key(&mut cells, root);
    let mut file = vec![0; 0x1000];
    file[..4].copy_from_slice(b"regf");
    put(&mut file, 4, 9);
    put(&mut file, 8, 9);
    put(&mut file, 36, at);
    file.extend(cells);
    file
}
