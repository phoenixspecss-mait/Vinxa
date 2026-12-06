use crate::{api, auth, models::{self, Meeting}};
use leptos::*;
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Evidence {
    id: String,
    meeting: String,
    at: Option<u64>,
}

#[derive(PartialEq, Eq)]
struct Node {
    kind: &'static str,
    label: String,
    evidence: BTreeSet<Evidence>,
}

#[derive(Default, PartialEq, Eq)]
struct Graph {
    keys: BTreeMap<(&'static str, String), usize>,
    nodes: Vec<Node>,
    links: BTreeMap<(usize, usize, &'static str), BTreeSet<Evidence>>,
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl Graph {
    fn node(&mut self, kind: &'static str, key: String, label: &str, evidence: &Evidence) -> usize {
        let id = *self.keys.entry((kind, key)).or_insert_with(|| {
            let index = self.nodes.len();
            self.nodes.push(Node { kind, label: label.trim().into(), evidence: BTreeSet::new() });
            index
        });
        self.nodes[id].evidence.insert(evidence.clone());
        id
    }

    fn link(&mut self, from: usize, to: usize, label: &'static str, evidence: &Evidence) {
        self.links.entry((from, to, label)).or_default().insert(evidence.clone());
    }

    fn from_meetings(meetings: &[Meeting]) -> Self {
        let mut graph = Self::default();
        for meeting in meetings {
            let evidence = |at| Evidence { id: meeting.id.clone(), meeting: meeting.title.clone(), at };
            let root = graph.node("Meeting", meeting.id.clone(), &meeting.title, &evidence(None));
            let people = |name: &str| {
                let name = normalized(name);
                if name.starts_with("speaker ") || name.starts_with("spk_") { format!("{}:{name}", meeting.id) }
                else { name }
            };
            for speaker in meeting.speakers.values().filter(|name| !name.trim().is_empty()) {
                let at = evidence(None);
                let id = graph.node("Person", people(speaker), speaker, &at);
                graph.link(root, id, "participant", &at);
            }
            for decision in &meeting.notes.decisions {
                let at = evidence(Some(decision.at_ms));
                let id = graph.node("Decision", normalized(&decision.text), &decision.text, &at);
                graph.link(root, id, "decided", &at);
            }
            for task in &meeting.notes.actions {
                let at = evidence(Some(task.at_ms));
                let id = graph.node("Task", normalized(&task.task), &task.task, &at);
                graph.link(root, id, if task.done { "completed task" } else { "discussed task" }, &at);
                if !task.owner.trim().is_empty() {
                    let person = graph.node("Person", people(&task.owner), &task.owner, &at);
                    graph.link(id, person, if task.confirmed { "assigned to" } else { "proposed owner" }, &at);
                }
                if !task.due.trim().is_empty() {
                    let key = if task.due.len() == 10 && task.due.chars().all(|character| character.is_ascii_digit() || character == '-') {
                        normalized(&task.due)
                    } else { format!("{}:{}", meeting.id, normalized(&task.due)) };
                    let deadline = graph.node("Deadline", key, &task.due, &at);
                    graph.link(id, deadline, "due", &at);
                }
            }
            for entity in &meeting.notes.entities {
                let kind = match entity.kind.as_str() {
                    "project" => "Project", "problem" => "Problem", "idea" => "Idea", _ => continue,
                };
                let at = evidence(Some(entity.at_ms));
                let key = if kind != "Project" && !entity.project.trim().is_empty() {
                    format!("{}:{}", normalized(&entity.project), normalized(&entity.label))
                } else { normalized(&entity.label) };
                let id = graph.node(kind, key, &entity.label, &at);
                graph.link(root, id, "discussed", &at);
                if kind != "Project" && !entity.project.trim().is_empty() {
                    let project = graph.node("Project", normalized(&entity.project), &entity.project, &at);
                    graph.link(project, id, "related to", &at);
                }
            }
        }
        graph
    }
}

fn color(kind: &str) -> &'static str {
    match kind {
        "Meeting" => "#555edb", "Person" => "#f975a4", "Project" => "#17845e", "Decision" => "#8862dc",
        "Task" => "#b35622", "Deadline" => "#756229", "Problem" => "#a23b44", _ => "#0d7384",
    }
}

fn source_link(item: Evidence) -> impl IntoView {
    let label = if let Some(at) = item.at { format!("{} · {}", item.meeting, models::clock(at)) } else { item.meeting };
    let href = item.at.map_or_else(|| format!("/m/{}", item.id), |at| format!("/m/{}?at={at}", item.id));
    view! { <li><a class="text-button" href=href>{label}</a></li> }
}

#[component]
pub fn MemoryPage() -> impl IntoView {
    let meetings = create_rw_signal(Vec::<Meeting>::new());
    let query = create_rw_signal(String::new());
    let kind = create_rw_signal(String::new());
    let focus = create_rw_signal(None::<usize>);
    let state = create_rw_signal("Loading saved meetings…".to_owned());
    spawn_local(async move {
        match api::saved_history().await {
            Ok(mut records) => {
                if !auth::configured() && records.is_empty() { records.push(models::demo_meeting()); }
                let _ = meetings.try_set(records);
                let _ = state.try_set(String::new());
            }
            Err(error) => { let _ = state.try_set(error); }
        }
    });
    let graph = create_memo(move |_| {
        std::rc::Rc::new(Graph::from_meetings(&meetings.get()))
    });
    let visible = move || {
        let graph = graph.get();
        let query = normalized(&query.get());
        let kind = kind.get();
        graph.nodes.iter().enumerate().filter_map(|(id, node)| {
            ((kind.is_empty() || kind == node.kind)
                && (query.is_empty() || normalized(&node.label).contains(&query)))
                .then_some(id)
        }).collect::<Vec<_>>()
    };
    view! {
        <main class="copilot-page memory-page" id="main-content">
            <div class="copilot-buttons">
                <a class="brand" href="/"><span class="brand-mark" aria-hidden="true"></span>"RECAP"</a>
                <a class="text-button" href="/#recorder">"Recorder"</a>
                {auth::configured().then(|| view! { <a class="text-button" href="/account">"Account"</a> })}
            </div>
            <h1>"Conversation memory"</h1>
            <div class="copilot-fields graph-controls">
                <label>"Search memory"<input type="search" on:input=move |event| { query.set(event_target_value(&event)); focus.set(None); }/></label>
                <label>"Node type"<select on:change=move |event| { kind.set(event_target_value(&event)); focus.set(None); }>
                    <option value="">"All types"</option>
                    {["Meeting", "Person", "Project", "Decision", "Task", "Problem", "Deadline", "Idea"].into_iter().map(|kind| view! {
                        <option value=kind>{kind}</option>
                    }).collect_view()}
                </select></label>
            </div>
            <p role="status">{move || state.get()}</p>
            <div class="memory-grid">
                <div class="paper memory-diagram">
                    {move || {
                        let graph = graph.get();
                        let selected = focus.get();
                        let matches = visible();
                        let shown = if let Some(id) = selected {
                            std::iter::once(id).chain(graph.links.keys().filter_map(|(from, to, _)| {
                                if *from == id { Some(*to) } else if *to == id { Some(*from) } else { None }
                            }).collect::<BTreeSet<_>>()).take(30).collect::<Vec<_>>()
                        } else {
                            matches.iter().copied().take(30).collect::<Vec<_>>()
                        };
                        if shown.is_empty() {
                            return view! { <p>"No matching nodes."</p> }.into_view();
                        }
                        let count = shown.len().saturating_sub(1).max(1);
                        let positions = shown.iter().enumerate().map(|(index, id)| {
                            let angle = (index.saturating_sub(1)) as f64 * std::f64::consts::TAU / count as f64;
                            let (x, y) = if index == 0 { (360.0, 240.0) } else {
                                let radius = if count > 13 && index % 2 == 0 { 0.65 } else { 1.0 };
                                (360.0 + 280.0 * radius * angle.cos(), 240.0 + 174.0 * radius * angle.sin())
                            };
                            (*id, (x, y))
                        }).collect::<BTreeMap<_, _>>();
                        let edges = graph.links.keys().filter_map(|(from, to, _)| {
                            let &(x1, y1) = positions.get(from)?;
                            let &(x2, y2) = positions.get(to)?;
                            Some(view! { <line x1=x1 y1=y1 x2=x2 y2=y2/> })
                        }).collect_view();
                        let nodes = shown.into_iter().map(|id| {
                            let (x, y) = positions[&id];
                            let node = &graph.nodes[id];
                            let label = node.label.chars().take(15).collect::<String>();
                            view! {
                                <g transform=format!("translate({x} {y})") on:click=move |_| focus.set(Some(id))>
                                    <title>{node.label.clone()}</title>
                                    <circle r=if selected == Some(id) { "34" } else { "29" } fill=color(node.kind)/>
                                    <text text-anchor="middle" y="4">{label}</text>
                                </g>
                            }
                        }).collect_view();
                        view! { <svg viewBox="0 0 720 480" aria-label="Connections between saved meetings">{edges}{nodes}</svg> }.into_view()
                    }}
                </div>
                <section class="paper memory-detail">
                    {move || {
                        let graph = graph.get();
                        if let Some(id) = focus.get().filter(|id| *id < graph.nodes.len()) {
                            let node = &graph.nodes[id];
                            let links = graph.links.iter().filter_map(|(&(from, to, label), sources)| {
                                let other = if from == id { to } else if to == id { from } else { return None };
                                Some((other, label, sources.len()))
                            }).map(|(other, label, count)| view! {
                                <li><button class="text-button" type="button" on:click=move |_| focus.set(Some(other))>
                                    {format!("{label} · {} ({count})", graph.nodes[other].label)}
                                </button></li>
                            }).collect_view();
                            return view! {
                                <button class="text-button" type="button" on:click=move |_| focus.set(None)>"All matching nodes"</button>
                                <h2>{node.label.clone()}</h2><p>{node.kind}</p>
                                <h3>"Connected nodes"</h3><ul>{links}</ul>
                                <h3>"Meeting evidence"</h3><ul>{node.evidence.iter().cloned().map(source_link).collect_view()}</ul>
                            }.into_view();
                        }
                        view! { <h2>"Nodes"</h2><ul>{visible().into_iter().map(|id| {
                            let node = &graph.nodes[id];
                            view! { <li><button class="text-button" type="button" on:click=move |_| focus.set(Some(id))>
                                {format!("{} · {}", node.kind, node.label)}
                            </button></li> }
                        }).collect_view()}</ul> }.into_view()
                    }}
                </section>
            </div>
        </main>
    }
}
