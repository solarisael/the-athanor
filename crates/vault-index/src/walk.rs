use crate::{
    MAX_FILE_BYTES,
    platform::{self, Dir},
    rank::Index,
};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    io::{Error, ErrorKind, Read, Result},
    path::Path,
};
use vault_documents::Format;

const MAX_FILES: usize = 5000;
const IGNORED: &[&str] = &[
    ".internal",
    ".git",
    ".hg",
    ".svn",
    ".cache",
    ".idea",
    ".next",
    ".nuxt",
    ".turbo",
    "node_modules",
    "vendor",
    "dist",
    "build",
    "coverage",
    "target",
    "out",
    ".env",
    ".athanor-room.json",
    "package-lock.json",
];

pub(super) fn scan(root: &Dir, warnings: &mut Vec<String>, index: &mut Index) -> Result<()> {
    let rules = match rules(root) {
        Ok(rules) => rules,
        Err(error) => {
            warnings.push(format!(
                ".gitignore: refused symbolic link or unusable ignore rules ({error}); scan stopped"
            ));
            return Ok(());
        }
    };
    let mut walk = Walk {
        rules,
        warnings,
        index,
        files: 0,
    };
    walk.directory(root, Path::new(""))?;

    if walk.files == MAX_FILES {
        walk.warnings
            .push("Vault file limit reached; partial results".into());
    }
    Ok(())
}

fn rules(root: &Dir) -> Result<Gitignore> {
    let mut builder = GitignoreBuilder::new("");
    let source = match read(root, Path::new(".gitignore")) {
        Ok(source) => source,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };
    for line in source.lines() {
        builder.add_line(None, line).map_err(Error::other)?;
    }
    builder.build().map_err(Error::other)
}

fn read(parent: &Dir, name: &Path) -> Result<String> {
    let file = platform::file(parent, name)?;
    let metadata = file.metadata()?;

    if !metadata.is_file() {
        return Err(Error::other("not a regular file"));
    }
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Err(Error::other("file too large"));
    }

    let mut body = String::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_string(&mut body)?;

    if body.len() > MAX_FILE_BYTES {
        return Err(Error::other("file too large"));
    }
    Ok(body)
}

struct Walk<'a> {
    rules: Gitignore,
    warnings: &'a mut Vec<String>,
    index: &'a mut Index,
    files: usize,
}

impl Walk<'_> {
    fn directory(&mut self, dir: &Dir, parent: &Path) -> Result<()> {
        let mut entries = platform::entries(dir)?;
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, kind) in entries {
            let path = parent.join(&name);

            if self.files == MAX_FILES {
                break;
            }
            let Some(name) = name.to_str() else {
                self.warnings
                    .push(format!("{}: invalid UTF-8 filename", path.display()));
                continue;
            };
            if kind.is_symlink() {
                self.warnings
                    .push(format!("{}: refused symbolic link", path.display()));
                continue;
            }
            if ignored(name) || self.rules.matched(&path, kind.is_dir()).is_ignore() {
                continue;
            }

            if let Err(error) = self.visit(dir, Path::new(name), &path, kind.is_dir())
                && error.kind() != ErrorKind::NotFound
            {
                self.warnings.push(format!("{}: {error}", path.display()));
            }
        }
        Ok(())
    }

    fn visit(&mut self, dir: &Dir, name: &Path, path: &Path, is_dir: bool) -> Result<()> {
        if is_dir {
            if path.components().count() > 64 {
                return Err(Error::other("directory too deep"));
            }
            return self.directory(&platform::child(dir, name)?, path);
        }

        let Some(format) = Format::detect(name) else {
            return Ok(());
        };
        self.files += 1;
        let body = read(dir, name)?;
        let id = path
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let diagnostics =
            vault_documents::parse(format, &body, |passage| self.index.add(&id, passage));
        self.warnings.extend(
            diagnostics
                .into_iter()
                .map(|message| format!("{id}: {message}")),
        );
        Ok(())
    }
}

fn ignored(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    IGNORED.contains(&lower.as_str())
        || lower.starts_with(".env.")
        || lower
            .split(['.', '-', '_'])
            .any(|part| matches!(part, "secret" | "secrets" | "credential" | "credentials"))
}
