use crate::model::Topic;
use anyhow::{Context, Result};
use directories::BaseDirs;
use std::env;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Storage {
    topics_dir: PathBuf,
}

impl Storage {
    pub fn new() -> Result<Self> {
        let base_dir = if let Ok(dir) = env::var("TCHAT_DATA_DIR")
            && !dir.trim().is_empty()
        {
            PathBuf::from(dir)
        } else if let Some(base) = BaseDirs::new() {
            base.home_dir().join(".local").join("share").join("tchat")
        } else {
            PathBuf::from(".tchat_data")
        };

        let topics_dir = base_dir.join("topics");
        fs::create_dir_all(&topics_dir)
            .with_context(|| format!("Failed to create topics dir: {}", topics_dir.display()))?;

        Ok(Self { topics_dir })
    }

    fn topic_path(&self, id: Uuid) -> PathBuf {
        self.topics_dir.join(format!("{id}.json"))
    }

    pub fn load_topics(&self) -> Result<Vec<Topic>> {
        let mut topics = Vec::new();
        if !self.topics_dir.exists() {
            return Ok(topics);
        }

        for entry in fs::read_dir(&self.topics_dir)? {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path)
                && let Ok(topic) = serde_json::from_str::<Topic>(&raw)
            {
                topics.push(topic);
            }
        }

        topics.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(topics)
    }

    pub fn save_topic(&self, topic: &Topic) -> Result<()> {
        fs::create_dir_all(&self.topics_dir)?;
        let path = self.topic_path(topic.id);
        let tmp_path = self.topics_dir.join(format!(".{}.json.tmp", topic.id));
        let json = serde_json::to_string_pretty(topic)?;
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, &path)?;
        Ok(())
    }

    pub fn delete_topic(&self, id: Uuid) -> Result<()> {
        let path = self.topic_path(id);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}
