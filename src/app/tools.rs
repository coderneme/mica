use super::*;
use std::collections::BTreeSet;

impl Project {
    pub fn inspect(&self, name: &str, expand: bool, uncertain: bool) -> Result<Value> {
        let symbol = self.defs.get(name).ok_or_else(|| {
            Pos::start("main.mica").error("E_NAME", format!("unknown symbol {name}"))
        })?;
        let mut affected = BTreeSet::from([name]);
        let mut callers = Vec::new();
        for (id, d) in &self.defs {
            if d.deps.contains(name) {
                callers.push(id);
            }
        }
        loop {
            let n = affected.len();
            for (id, d) in &self.defs {
                if uncertain || d.deps.iter().any(|x| affected.contains(x.as_str())) {
                    affected.insert(id);
                }
            }
            if affected.len() == n {
                break;
            }
        }
        let tests = affected
            .iter()
            .filter(|n| self.defs[**n].test)
            .collect::<Vec<_>>();
        let refs = symbol
            .deps
            .iter()
            .filter_map(|n| {
                self.defs
                    .get(n)
                    .map(|d| json!({"name":n,"signature":d.signature,"location":d.pos}))
            })
            .collect::<Vec<_>>();
        let mut report = json!({
            "symbol":name,"signature":symbol.signature,"location":symbol.pos,
            "dependencies":refs,"callers":callers,"affected":affected,"tests":tests,
            "needs":self.needs.keys().collect::<Vec<_>>(),"effects":[],
            "incomplete":uncertain,"truncated":false,
        });
        if expand {
            report["source"] = Value::from(symbol.source.clone());
        }
        Ok(report)
    }
}
