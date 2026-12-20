use attnd_approval::{Call, Rule, Verdict, judge};

use crate::border::{self, Buf, Reader, Writer};

const ALLOWED: usize = 0;
const ASK: usize = 1;

#[unsafe(no_mangle)]
unsafe extern "C" fn attn_approval_judge(input: *const u8, len: usize) -> Buf {
    unsafe {
        border::call(input, len, |r: &mut Reader, w: &mut Writer| {
            let call = Call {
                tool: r.str(),
                command: r.str(),
                url: r.str(),
            };
            let count = r.u32();
            let rules: Vec<Rule> = (0..count)
                .map(|_| Rule {
                    tool: r.str(),
                    pattern: r.str(),
                })
                .collect();
            match judge(&call, &rules) {
                Verdict::Allowed { rule } => {
                    w.u32(ALLOWED);
                    w.u32(rule);
                }
                Verdict::Ask {
                    commands,
                    choices,
                    pick,
                } => {
                    w.u32(ASK);
                    w.u32(commands.len());
                    for words in &commands {
                        w.u32(words.len());
                        for word in words {
                            w.str(word);
                        }
                    }
                    w.u32(choices.len());
                    for choice in &choices {
                        for &keep in choice {
                            w.u32(keep as usize);
                        }
                    }
                    w.u32(pick);
                }
            }
        })
    }
}
