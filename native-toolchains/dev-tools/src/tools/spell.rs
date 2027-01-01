//! Native spelling and prose checkers: `codespell`, `typos`, and `alex`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

/// High-confidence programming and documentation misspellings (lowercase -> correction).
const TYPOS: &[(&str, &str)] = &[
    ("abscence", "absence"),
    ("acceptible", "acceptable"),
    ("accidentaly", "accidentally"),
    ("accomodate", "accommodate"),
    ("occurence", "occurrence"),
    ("occured", "occurred"),
    ("occuring", "occurring"),
    ("achive", "achieve"),
    ("acheive", "achieve"),
    ("acknowlege", "acknowledge"),
    ("actualy", "actually"),
    ("additonal", "additional"),
    ("adress", "address"),
    ("agressive", "aggressive"),
    ("algorithim", "algorithm"),
    ("alreay", "already"),
    ("annoucement", "announcement"),
    ("anomoly", "anomaly"),
    ("apparantly", "apparently"),
    ("appliction", "application"),
    ("appropiate", "appropriate"),
    ("arguement", "argument"),
    ("arithmatic", "arithmetic"),
    ("arragement", "arrangement"),
    ("assigment", "assignment"),
    ("asyncronous", "asynchronous"),
    ("attemp", "attempt"),
    ("autenticate", "authenticate"),
    ("authorative", "authoritative"),
    ("avaliable", "available"),
    ("availible", "available"),
    ("backword", "backward"),
    ("basicly", "basically"),
    ("becuase", "because"),
    ("beacuse", "because"),
    ("begining", "beginning"),
    ("behavoir", "behavior"),
    ("beleive", "believe"),
    ("benificial", "beneficial"),
    ("boundry", "boundary"),
    ("buisness", "business"),
    ("calender", "calendar"),
    ("cancle", "cancel"),
    ("catagory", "category"),
    ("chage", "change"),
    ("charater", "character"),
    ("childern", "children"),
    ("choosen", "chosen"),
    ("comitted", "committed"),
    ("commited", "committed"),
    ("commiting", "committing"),
    ("comparsion", "comparison"),
    ("compatability", "compatibility"),
    ("compatable", "compatible"),
    ("completly", "completely"),
    ("componet", "component"),
    ("concurent", "concurrent"),
    ("configuratoin", "configuration"),
    ("confim", "confirm"),
    ("conneciton", "connection"),
    ("consistant", "consistent"),
    ("constaint", "constraint"),
    ("contian", "contain"),
    ("contians", "contains"),
    ("controll", "control"),
    ("convertor", "converter"),
    ("correspoding", "corresponding"),
    ("curent", "current"),
    ("deamon", "daemon"),
    ("decison", "decision"),
    ("defalt", "default"),
    ("definately", "definitely"),
    ("definiton", "definition"),
    ("delimeter", "delimiter"),
    ("dependant", "dependent"),
    ("dependancy", "dependency"),
    ("deprected", "deprecated"),
    ("descibe", "describe"),
    ("desciption", "description"),
    ("developement", "development"),
    ("dictonary", "dictionary"),
    ("differnt", "different"),
    ("dificult", "difficult"),
    ("directoy", "directory"),
    ("disapear", "disappear"),
    ("docuemnt", "document"),
    ("doesnt", "doesn't"),
    ("elemnt", "element"),
    ("emty", "empty"),
    ("enironment", "environment"),
    ("enviroment", "environment"),
    ("equipement", "equipment"),
    ("eror", "error"),
    ("exampel", "example"),
    ("excpetion", "exception"),
    ("exectue", "execute"),
    ("existance", "existence"),
    ("experiement", "experiment"),
    ("explicity", "explicitly"),
    ("extention", "extension"),
    ("failuer", "failure"),
    ("fiel", "file"),
    ("finaly", "finally"),
    ("follwing", "following"),
    ("foriegn", "foreign"),
    ("foward", "forward"),
    ("fucntion", "function"),
    ("funtion", "function"),
    ("gaurantee", "guarantee"),
    ("genric", "generic"),
    ("goverment", "government"),
    ("grammer", "grammar"),
    ("guarentee", "guarantee"),
    ("heigth", "height"),
    ("hierachy", "hierarchy"),
    ("identifer", "identifier"),
    ("imediately", "immediately"),
    ("implemetation", "implementation"),
    ("implmentation", "implementation"),
    ("incompatabile", "incompatible"),
    ("independant", "independent"),
    ("indicies", "indices"),
    ("inferface", "interface"),
    ("informatoin", "information"),
    ("inital", "initial"),
    ("initalize", "initialize"),
    ("initialze", "initialize"),
    ("interger", "integer"),
    ("interupt", "interrupt"),
    ("invlaid", "invalid"),
    ("keybord", "keyboard"),
    ("knowlege", "knowledge"),
    ("langauge", "language"),
    ("lenght", "length"),
    ("libary", "library"),
    ("licese", "license"),
    ("maintainance", "maintenance"),
    ("managment", "management"),
    ("mesage", "message"),
    ("milliseond", "millisecond"),
    ("mismach", "mismatch"),
    ("modifiy", "modify"),
    ("moniter", "monitor"),
    ("muli", "multi"),
    ("neccessary", "necessary"),
    ("necesary", "necessary"),
    ("notfication", "notification"),
    ("numebr", "number"),
    ("objec", "object"),
    ("ommit", "omit"),
    ("opertaion", "operation"),
    ("optmize", "optimize"),
    ("origional", "original"),
    ("overide", "override"),
    ("paramater", "parameter"),
    ("paramter", "parameter"),
    ("partiton", "partition"),
    ("perfromance", "performance"),
    ("perfomance", "performance"),
    ("permision", "permission"),
    ("persistant", "persistent"),
    ("poiner", "pointer"),
    ("postion", "position"),
    ("prefered", "preferred"),
    ("previos", "previous"),
    ("priviledge", "privilege"),
    ("proccess", "process"),
    ("prodecure", "procedure"),
    ("progess", "progress"),
    ("progam", "program"),
    ("propetry", "property"),
    ("protocal", "protocol"),
    ("recieve", "receive"),
    ("recieved", "received"),
    ("recieving", "receiving"),
    ("recomend", "recommend"),
    ("redudant", "redundant"),
    ("refrence", "reference"),
    ("refered", "referred"),
    ("relvant", "relevant"),
    ("remian", "remain"),
    ("reponsible", "responsible"),
    ("repostory", "repository"),
    ("reqest", "request"),
    ("requied", "required"),
    ("requirment", "requirement"),
    ("resouce", "resource"),
    ("responce", "response"),
    ("retreive", "retrieve"),
    ("retun", "return"),
    ("scedule", "schedule"),
    ("seperate", "separate"),
    ("seperator", "separator"),
    ("sequnce", "sequence"),
    ("serialze", "serialize"),
    ("shoud", "should"),
    ("signifcant", "significant"),
    ("similiar", "similar"),
    ("spefic", "specific"),
    ("statment", "statement"),
    ("stoped", "stopped"),
    ("stucture", "structure"),
    ("submited", "submitted"),
    ("succes", "success"),
    ("sucess", "success"),
    ("sucessful", "successful"),
    ("supress", "suppress"),
    ("synchronus", "synchronous"),
    ("teh", "the"),
    ("temorary", "temporary"),
    ("thier", "their"),
    ("threhold", "threshold"),
    ("timout", "timeout"),
    ("tranform", "transform"),
    ("triger", "trigger"),
    ("ubound", "unbound"),
    ("undefind", "undefined"),
    ("unfortunatly", "unfortunately"),
    ("unkown", "unknown"),
    ("unneccessary", "unnecessary"),
    ("untill", "until"),
    ("updte", "update"),
    ("usally", "usually"),
    ("vaild", "valid"),
    ("validaton", "validation"),
    ("varaible", "variable"),
    ("varible", "variable"),
    ("vertify", "verify"),
    ("visble", "visible"),
    ("warnnig", "warning"),
    ("wich", "which"),
    ("withing", "within"),
    ("writting", "writing"),
];

/// Inclusive-language suggestions for `alex` (phrase -> neutral alternative).
const ALEX_RULES: &[(&str, &str)] = &[
    ("whitelist", "allowlist"),
    ("blacklist", "denylist"),
    ("master branch", "main branch"),
    ("sanity check", "confidence check"),
    ("dummy value", "placeholder value"),
    ("grandfathered", "legacy"),
    ("guys", "folks / everyone"),
    ("mankind", "humankind"),
    ("manpower", "workforce"),
    ("middleman", "intermediary"),
    ("just click", "click"),
    ("simply run", "run"),
    ("obviously", "clearly / omit"),
    ("crippled", "disabled / degraded"),
    ("lame", "weak / unhelpful"),
    ("crazy", "unexpected / surprising"),
    ("insane", "extreme / surprising"),
];

fn lookup_typo(word: &str) -> Option<&'static str> {
    let lower = word.to_ascii_lowercase();
    TYPOS
        .iter()
        .find(|(bad, _)| *bad == lower)
        .map(|(_, good)| *good)
}

fn load_ignore_words(args: &ToolArgs, candidates: &[&str]) -> HashSet<String> {
    let mut ignored = HashSet::new();
    if let Some(raw) = util::read_config(args.config.as_deref(), args.root(), candidates) {
        if raw.trim_start().starts_with('{') {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                for key in ["ignore-words-list", "allow"] {
                    if let Some(arr) = val.get(key).and_then(|v| v.as_array()) {
                        for item in arr.iter().filter_map(|v| v.as_str()) {
                            ignored.insert(item.to_ascii_lowercase());
                        }
                    }
                }
            }
        } else {
            for line in raw.lines() {
                let w = line.trim();
                if !w.is_empty() && !w.starts_with('#') {
                    ignored.insert(w.to_ascii_lowercase());
                }
            }
        }
    }
    ignored
}

fn is_scannable_text(path: &Path) -> bool {
    let ext = util::ext_lower(path);
    !matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "pdf"
            | "zip"
            | "gz"
            | "tar"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "o"
            | "a"
            | "rlib"
            | "wasm"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "lock"
    )
}

fn scan_spelling(
    tool: &str,
    exit_code: i32,
    split_camel: bool,
    args: &ToolArgs,
    cfg_files: &[&str],
) -> Result<ToolReport, String> {
    let root = args.root();
    let ignored = load_ignore_words(args, cfg_files);
    let mut report = ToolReport::new(tool, exit_code);

    for path in util::collect_files(&args.paths, is_scannable_text) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut updated = if args.fix {
            String::with_capacity(content.len())
        } else {
            String::new()
        };
        let mut changed = false;

        for (idx, raw) in content.split_inclusive('\n').enumerate() {
            let line_no = idx + 1;
            let body = util::strip_eol(raw);
            let eol = &raw[body.len()..];
            let mut fixed_line = if args.fix {
                body.to_string()
            } else {
                String::new()
            };

            let mut byte = 0usize;
            let bytes = body.as_bytes();
            while byte < bytes.len() {
                if bytes[byte].is_ascii_alphabetic() {
                    let start = byte;
                    while byte < bytes.len()
                        && (bytes[byte].is_ascii_alphanumeric() || bytes[byte] == b'_')
                    {
                        byte += 1;
                    }
                    let token = &body[start..byte];
                    let words: Vec<&str> = if split_camel {
                        util::split_ident_words(token)
                    } else if token.chars().all(|c| c.is_ascii_alphabetic()) {
                        vec![token]
                    } else {
                        Vec::new()
                    };
                    for word in words {
                        if word.len() < 3 || ignored.contains(&word.to_ascii_lowercase()) {
                            continue;
                        }
                        if let Some(fix) = lookup_typo(word) {
                            let col = body[..start].chars().count() + 1;
                            report.findings.push(Finding::new(
                                tool,
                                "typo",
                                Severity::Warning,
                                &rel,
                                line_no,
                                col,
                                format!("\"{word}\" should be \"{fix}\""),
                            ));
                            if args.fix {
                                fixed_line = fixed_line.replace(word, fix);
                                changed = true;
                            }
                        }
                    }
                } else {
                    byte += 1;
                }
            }
            if args.fix {
                updated.push_str(&fixed_line);
                updated.push_str(eol);
            }
        }
        if args.fix && changed && updated != content {
            fs::write(&path, updated).map_err(|e| format!("{}: {e}", path.display()))?;
            report.files_modified += 1;
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `codespell` (exit code 65 on findings, matching upstream).
pub fn run_codespell(args: &ToolArgs) -> Result<ToolReport, String> {
    scan_spelling("codespell", 65, false, args, &[".codespellrc", ".codespell-ignore"])
}

/// Native `typos` (exit code 2 on findings, camelCase/snake_case aware).
pub fn run_typos(args: &ToolArgs) -> Result<ToolReport, String> {
    scan_spelling("typos", 2, true, args, &["_typos.toml", "typos.toml"])
}

/// Native `alex` inclusive-language checker for Markdown and plain text.
pub fn run_alex(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let allowed = load_ignore_words(args, &[".alexrc", ".alexrc.json"]);
    let mut report = ToolReport::new("alex", 1);

    let files = util::collect_files(&args.paths, |p| {
        matches!(util::ext_lower(p).as_str(), "md" | "markdown" | "txt" | "rst")
    });
    for path in files {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut fence = None;
        let mut ignore_next = false;

        for (idx, raw) in content.lines().enumerate() {
            let line_no = idx + 1;
            if raw.contains("alex ignore") {
                ignore_next = true;
                continue;
            }
            if util::update_fence(raw, &mut fence) || fence.is_some() {
                continue;
            }
            if ignore_next {
                ignore_next = false;
                continue;
            }
            let lower = raw.to_ascii_lowercase();
            for &(phrase, replacement) in ALEX_RULES {
                if allowed.contains(phrase) {
                    continue;
                }
                if let Some(pos) = lower.find(phrase) {
                    let before_ok = pos == 0 || !lower.as_bytes()[pos - 1].is_ascii_alphanumeric();
                    let end = pos + phrase.len();
                    let after_ok =
                        end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
                    if before_ok && after_ok {
                        let col = raw[..pos].chars().count() + 1;
                        report.findings.push(Finding::new(
                            "alex",
                            "inclusive-language",
                            Severity::Warning,
                            &rel,
                            line_no,
                            col,
                            format!(
                                "consider replacing \"{phrase}\" with \"{replacement}\""
                            ),
                        ));
                    }
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
