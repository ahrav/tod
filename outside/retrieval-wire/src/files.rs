use std::collections::BTreeMap;

pub trait Files {
    fn read(&mut self, name: &str) -> Option<Vec<u8>>;
    fn list(&mut self) -> Vec<String>;
    fn cut(&mut self, name: &str);
    fn append(&mut self, name: &str, bytes: &[u8]);
    fn sync(&mut self, name: &str);
    fn rename(&mut self, from: &str, to: &str);
    fn sync_dir(&mut self);
    fn create_new(&mut self, name: &str) -> bool;
    fn remove(&mut self, name: &str);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crash {
    Death,
    Power,
}

impl Crash {
    pub fn name(self) -> &'static str {
        match self {
            Crash::Death => "the process ends",
            Crash::Power => "the power is lost",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Made {
    names: BTreeMap<String, usize>,
    bodies: Vec<Vec<u8>>,
    kept_names: BTreeMap<String, usize>,
    kept: Vec<Option<Vec<u8>>>,
}

impl Made {
    pub fn crash(&mut self, kind: Crash) {
        if kind == Crash::Power {
            self.names = self.kept_names.clone();
            let kept = self.kept.iter();
            self.bodies = kept.map(|body| body.clone().unwrap_or_default()).collect();
        }
    }

    fn file(&mut self, name: &str) -> usize {
        if let Some(file) = self.names.get(name) {
            return *file;
        }
        self.bodies.push(Vec::new());
        self.kept.push(None);
        self.names.insert(name.to_owned(), self.bodies.len() - 1);
        self.bodies.len() - 1
    }
}

impl Files for Made {
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        self.names.get(name).map(|file| self.bodies[*file].clone())
    }

    fn list(&mut self) -> Vec<String> {
        self.names.keys().cloned().collect()
    }

    fn cut(&mut self, name: &str) {
        let file = self.file(name);
        self.bodies[file].clear();
    }

    fn append(&mut self, name: &str, bytes: &[u8]) {
        let file = self.file(name);
        self.bodies[file].extend_from_slice(bytes);
    }

    fn sync(&mut self, name: &str) {
        if let Some(file) = self.names.get(name) {
            self.kept[*file] = Some(self.bodies[*file].clone());
        }
    }

    fn rename(&mut self, from: &str, to: &str) {
        if let Some(file) = self.names.remove(from) {
            self.names.insert(to.to_owned(), file);
        }
    }

    fn sync_dir(&mut self) {
        self.kept_names = self.names.clone();
    }

    fn create_new(&mut self, name: &str) -> bool {
        let free = !self.names.contains_key(name);
        if free {
            self.file(name);
        }
        free
    }

    fn remove(&mut self, name: &str) {
        self.names.remove(name);
    }
}
