use super::*;
use std::collections::BTreeSet;

impl Project {
    // Describe one level of a checked type. Keep nested types by name and
    // leave default values and transaction conventions out of the report.
    pub fn entry_type(&self, ty: &str) -> Value {
        let Some(record) = self.defs.get(ty) else {
            return json!({"type": ty});
        };
        let mut info = json!({"type": ty, "required": {}, "defaulted": {}});
        for field in &record.fields {
            let group = if field.default.is_some() {
                "defaulted"
            } else {
                "required"
            };
            info[group][&field.name] = json!(field.ty);
        }
        info
    }

    pub fn inspect(&self, name: &str, expand: bool, problem: Option<&Fault>) -> Result<Value> {
        let mut callers = Vec::new();
        for (id, d) in &self.defs {
            if d.deps.contains(name) {
                callers.push(id);
            }
        }
        let Some(symbol) = self.defs.get(name) else {
            // A rename can leave references behind. Keep the checker's location
            // only when its first error identifies this exact missing name.
            if problem.and_then(|e| e.unresolved.as_deref()) == Some(name) {
                return Ok(json!({
                    "symbol":name,"callers":callers,"incomplete":true,"check_all":true
                }));
            }
            return Err(Pos::start("main.mica").error("E_NAME", format!("unknown symbol {name}")));
        };
        let uncertain = problem.is_some();
        let mut affected = BTreeSet::from([name]);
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
                self.defs.get(n).map(
                    |d| json!({"name":n,"signature":d.signature(&self.sources),"location":d.pos}),
                )
            })
            .collect::<Vec<_>>();
        let mut report = json!({
            "symbol":name,"signature":symbol.signature(&self.sources),"location":symbol.pos,
            "dependencies":refs,"callers":callers,"affected":affected,"tests":tests,
            "needs":self.needs.keys().collect::<Vec<_>>(),"effects":[],
            "incomplete":uncertain,"truncated":false,
        });
        if expand {
            report["source"] = Value::from(symbol.source(&self.sources));
        }
        Ok(report)
    }
}
