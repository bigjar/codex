//! Small bounded XML tree for package-local structural edits. No DTD, fetches or code execution.
use anyhow::{Result, ensure};
use quick_xml::{
    Reader, Writer,
    events::{BytesEnd, BytesStart, BytesText, Event},
};
use std::collections::BTreeMap;
#[derive(Clone, Debug)]
pub enum Item {
    Element(Node),
    Text(String),
    Other(Event<'static>),
}
#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub children: Vec<Item>,
}
impl Node {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            attrs: BTreeMap::new(),
            children: Vec::new(),
        }
    }
    pub fn attr(&self, name: &str) -> &str {
        self.attrs.get(name).map(String::as_str).unwrap_or("")
    }
    pub fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }
    pub fn children(&self) -> impl Iterator<Item = &Node> {
        self.children.iter().filter_map(|item| {
            if let Item::Element(node) = item {
                Some(node)
            } else {
                None
            }
        })
    }
    pub fn children_mut(&mut self) -> impl Iterator<Item = &mut Node> {
        self.children.iter_mut().filter_map(|item| {
            if let Item::Element(node) = item {
                Some(node)
            } else {
                None
            }
        })
    }
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children().find(|node| node.local() == name)
    }
    pub fn child_mut(&mut self, name: &str) -> Option<&mut Node> {
        self.children_mut().find(|node| node.local() == name)
    }
    pub fn text(&self) -> String {
        let mut text = String::new();
        for item in &self.children {
            match item {
                Item::Text(value) => text.push_str(value),
                Item::Element(node) => text.push_str(&node.text()),
                Item::Other(_) => {}
            }
        }
        text
    }
    pub fn set_text(&mut self, text: String) {
        self.children = vec![Item::Text(text)]
    }
    pub fn descendants<'a>(&'a self, name: &str, output: &mut Vec<&'a Node>) {
        for node in self.children() {
            if node.local() == name {
                output.push(node)
            }
            node.descendants(name, output)
        }
    }
    pub fn ensure_child(&mut self, name: &str) -> Result<&mut Node> {
        if self
            .child(name.rsplit(':').next().unwrap_or(name))
            .is_none()
        {
            self.children.push(Item::Element(Node::new(name)))
        }
        self.child_mut(name.rsplit(':').next().unwrap_or(name))
            .ok_or_else(|| anyhow::anyhow!("XML子节点缺失"))
    }
    pub fn remove_children(&mut self, names: &[&str]) {
        self.children
            .retain(|item| !matches!(item,Item::Element(node) if names.contains(&node.local())))
    }
}
pub fn parse(source: &str) -> Result<Node> {
    let mut reader = Reader::from_str(source);
    let mut stack = vec![Node::new("__document")];
    let mut count = 0;
    loop {
        match reader.read_event()? {
            Event::Start(event) | Event::Empty(event) => {
                let empty = source
                    .as_bytes()
                    .get(reader.buffer_position().saturating_sub(2) as usize)
                    == Some(&b'/');
                let mut node = Node::new(std::str::from_utf8(event.name().as_ref())?);
                for attr in event.attributes() {
                    let attr = attr?;
                    node.attrs.insert(
                        std::str::from_utf8(attr.key.as_ref())?.into(),
                        attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                            .into_owned(),
                    );
                }
                count += 1;
                ensure!(
                    count <= 200_000 && stack.len() <= 128,
                    "XML结构超过本地编辑上限"
                );
                if empty {
                    stack
                        .last_mut()
                        .ok_or_else(|| anyhow::anyhow!("XML根缺失"))?
                        .children
                        .push(Item::Element(node))
                } else {
                    stack.push(node)
                }
            }
            Event::End(_) => {
                ensure!(stack.len() > 1, "XML闭合无效");
                let node = stack.pop().ok_or_else(|| anyhow::anyhow!("XML结构缺失"))?;
                stack
                    .last_mut()
                    .ok_or_else(|| anyhow::anyhow!("XML根缺失"))?
                    .children
                    .push(Item::Element(node));
            }
            Event::Text(event) => stack
                .last_mut()
                .ok_or_else(|| anyhow::anyhow!("XML根缺失"))?
                .children
                .push(Item::Text(
                    quick_xml::escape::unescape(&event.decode()?)?.into_owned(),
                )),
            Event::CData(event) => stack
                .last_mut()
                .ok_or_else(|| anyhow::anyhow!("XML根缺失"))?
                .children
                .push(Item::Text(event.decode()?.into_owned())),
            Event::GeneralRef(event) => stack
                .last_mut()
                .ok_or_else(|| anyhow::anyhow!("XML根缺失"))?
                .children
                .push(Item::Text(
                    quick_xml::escape::unescape(&format!(
                        "&{};",
                        std::str::from_utf8(event.as_ref())?
                    ))?
                    .into_owned(),
                )),
            Event::DocType(_) => anyhow::bail!("Office XML不接受DTD"),
            Event::Eof => break,
            event => stack
                .last_mut()
                .ok_or_else(|| anyhow::anyhow!("XML根缺失"))?
                .children
                .push(Item::Other(event.into_owned())),
        }
    }
    ensure!(stack.len() == 1, "XML结构未闭合");
    Ok(stack.remove(0))
}
pub fn render(root: &Node) -> Result<String> {
    fn write(node: &Node, writer: &mut Writer<Vec<u8>>) -> Result<()> {
        if node.name != "__document" {
            let mut start = BytesStart::new(&node.name);
            for (key, value) in &node.attrs {
                start.push_attribute((key.as_str(), value.as_str()))
            }
            writer.write_event(Event::Start(start))?;
        }
        for item in &node.children {
            match item {
                Item::Element(node) => write(node, writer)?,
                Item::Text(value) => writer.write_event(Event::Text(BytesText::new(value)))?,
                Item::Other(event) => writer.write_event(event.clone())?,
            }
        }
        if node.name != "__document" {
            writer.write_event(Event::End(BytesEnd::new(&node.name)))?;
        }
        Ok(())
    }
    let mut writer = Writer::new(Vec::new());
    write(root, &mut writer)?;
    Ok(String::from_utf8(writer.into_inner())?)
}
