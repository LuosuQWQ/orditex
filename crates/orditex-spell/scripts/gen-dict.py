#!/usr/bin/env python3
"""生成 dict/en_common.dic：最常见英文词，一行一个，全小写。

为什么自己生成：项目离线，且要控制体积（<100KB）。词表只放**原形**，
复数 / -ed / -ing 交给 orditex-spell 的派生规则还原（见 src/lib.rs 的 lookup_derived），
所以这里不写 cats / walked / making。

用法：python scripts/gen-dict.py   （从 crate 根目录跑，覆盖写 dict/en_common.dic）
"""
import re
import sys
from pathlib import Path

# 词源按主题分段，方便人工增删。同一段里换行/空格都只是分隔。
SECTIONS = [
    # ---- 功能词 / 高频骨架 ----
    """
    a about above across after afterwards again against ago ahead all almost alone along already also although
    always am among amount an and another any anybody anyhow anyone anything anyway anywhere apart around as at
    away back be became because become been before behind being below beside besides best better between beyond
    both but by can cannot could did do does doing done down during each either else elsewhere enough even ever
    every everybody everyone everything everywhere except far few first for former from further get gets getting
    go goes going gone got had has have having he her here hers herself him himself his how however i if in into
    is it its itself just last later least less let like likely little lot lots made make makes making many may
    maybe me might mine more most mostly much must my myself near nearly neither never nevertheless next no nobody
    none nor not nothing now of off often on once one only onto or other others otherwise our ours ourselves out
    over own per perhaps quite rather really same say says second seldom she should since so some somebody somehow
    someone something sometimes somewhat somewhere soon still such than that the their theirs them themselves then
    there thereby therefore these they this those though through throughout thus to together too toward towards
    under until up upon us very via was we well were what whatever when whenever where whereas wherever whether
    which while who whoever whole whom whose why will with within without would yes yet you your yours yourself
    yourselves
    """,
    # ---- 基础动词（原形）----
    """
    accept achieve act add adjust admire admit adopt advise affect afford agree aim allow announce answer apologize
    appear apply appreciate approve argue arrange arrest arrive ask assist assume attach attend attract avoid awake
    bake balance ban bathe bear beat beg begin behave believe belong bend bet bind bite blame blend bless block
    blow boil borrow bounce bow brake breathe bring broadcast brush build burn burst bury buy calculate call calm
    camp cancel care carry carve catch cause celebrate change charge chase chat check cheer chew choose claim clap
    clean clear climb close collect combine comfort command comment commit compare compete complain complete
    compose concentrate concern conclude confirm connect consider consist contain continue contribute control
    convince cook copy correct cough count cover crash create cross cry cure cut damage dance dare deal decide
    declare decline decorate decrease defend define delay deliver demand deny depend describe deserve design desire
    destroy detail detect determine develop die dig disagree disappear discover discuss dislike display divide
    donate double doubt drag draw dream dress drink drive drop drown earn eat educate elect embrace employ empty
    encourage end enjoy enter escape establish estimate examine exchange excite excuse exercise exist expand expect
    explain explore express extend face fail fall feed feel fetch fight fill film find finish fit fix flash flee
    float flood flow fly fold follow forbid force forget forgive form found freeze frighten gain gather give glow
    govern grab graduate grant greet grin grow guarantee guard guess guide hate heal hear heat help hide hit hold
    hop hope hug hunt hurry hurt identify ignore imagine imitate improve include increase indicate inform injure
    insist inspire install intend introduce invent invite iron jog join joke judge jump keep kick kill kiss kneel
    knit knock know label land laugh launch lead lean learn leave lend lick lie lift light limit link listen live
    load lock look lose love lower maintain manage mark marry match matter mean measure meet melt mend mention mind
    miss mix move multiply murder name need notice obey observe obtain occur offer open operate order organize own
    pack paint park pass pause pay perform permit persuade pick pinch place plan plant play please point polish
    pollute possess pour praise pray prepare present press pretend prevent print produce promise pronounce protect
    prove provide publish pull pump punish push put question quit race rain raise reach react read realize receive
    recognize recommend reduce refuse regret relax release remain remember remind remove repair repeat replace reply
    report represent request rescue retire return reveal review ride ring rise risk roll rub ruin rule rush save
    scratch scream search see seem select sell send separate serve set settle sew shake share shave shine shoot shop
    shout show shrink shut sing sink sit ski sleep slide smell smile smoke sneeze snow solve sound speak spell spend
    spill spin split spoil spread stand stare start stay steal step stick sting stir stop store stretch strike
    struggle study submit succeed suffer suggest supply support suppose surprise survive swallow swim switch take
    talk taste teach tear tell tend test thank think throw tie touch train translate travel treat tremble trust try
    turn understand undo unite unlock upset urge use vanish visit volunteer vote wait wake walk wander want warm warn
    wash waste watch water wave wear weigh welcome whistle win wipe wish wonder work worry wrap write yell
    """,
    # ---- 常见名词：人 / 身体 / 家庭 ----
    """
    adult age aunt baby boss boy brother child children citizen colleague cousin crowd customer dad daddy daughter
    doctor employer enemy engineer expert family father fellow friend gentleman girl grandma grandmother grandpa
    grandfather guest guy husband kid lady lad leader man manager mate member men mother neighbour nephew niece
    nurse owner parent partner patient people person player police president prince princess professor pupil
    relative sir sister son staff stranger student teacher teenager uncle visitor waiter wife woman women worker
    writer youth
    arm back belly blood body bone brain breath cheek chest chin ear elbow eye eyebrow face finger fist foot
    forehead hair hand head heart heel hip knee leg lip lung mouth muscle nail neck nerve nose palm shoulder skin
    stomach throat thumb toe tongue tooth wrist
    """,
    # ---- 日常：时间 / 数字 ----
    """
    afternoon age anniversary autumn birthday century clock date dawn day decade dusk evening festival friday
    holiday hour january july june march may midnight minute moment monday month morning night noon november
    october saturday season second september spring summer sunday thursday today tomorrow tonight tuesday
    wednesday week weekend weekday winter year yesterday
    eight eighteen eighty eleven fifteen fifty five forty four fourteen hundred million nine nineteen ninety
    one seven seventeen seventy six sixteen sixty ten thousand three trillion twelve twenty two zero
    """,
    # ---- 食物 / 饮品 ----
    """
    apple banana bean beef beer bread breakfast burger butter cabbage cake candy carrot cheese cherry chicken
    coffee cookie corn cream dessert dinner dish drink egg fish flour food fork fruit garlic grape honey hungry
    ice jam juice kitchen knife lemon lunch meal meat menu milk mushroom noodle oil onion orange pancake pasta
    peach pear pepper pie pizza plate pork potato recipe rice salad salt sandwich sauce sausage soup spoon
    strawberry sugar tea thirsty toast tomato vegetable waiter water watermelon wine
    """,
    # ---- 家居 / 城市 ----
    """
    apartment balcony bathroom bed bedroom blanket bottle bowl box brush building bulb carpet ceiling chair city
    closet cloth couch cupboard curtain desk dish door drawer elevator fan fence flat floor frame fridge furniture
    garage garden gate glass heater home house key kitchen lamp landlord light lock mirror neighbour pillow plate
    rent roof room rug seat shelf shower sink sofa stair street table tap toilet towel town village wall window
    yard
    """,
    # ---- 自然 / 动物 / 天气 ----
    """
    air animal ant beach bee bird branch butterfly cat cloud coast cold dog dolphin duck dust eagle earth farm
    farmer field fire fish flower fog forest fox frog garden grass hill horse insect island jungle lake land leaf
    lizard moon mountain mouse ocean owl pig plant pond rain rat river rock root sand sea seed shark sheep sky
    snake snow soil star stone storm stream sun tiger tree turtle valley water wave weather whale wind wolf wood
    """,
    # ---- 工作 / 商业 / 钱 ----
    """
    account agreement bank bill brand budget business campaign career cash client company contract cost customer
    deadline deal debt department director duty employee employer expense factory fee firm fund goal hire income
    industry invoice job labor loss manager market marketing meeting memo money office order overtime pay
    payment price profit project purchase quality report revenue salary sale sales service share shop staff
    strike supplier supply tax team trade union wage work
    """,
    # ---- 科技 / 电脑 ----
    """
    address algorithm app application audio backup battery bit browser bug byte cable camera cell chip code
    computer data database debug desktop device disk display document download email engine file folder function
    hardware icon image inbox install internet keyboard laptop link machine mail memory message mobile monitor
    mouse network notification online password phone photo pixel platform printer program programmer protocol
    screen search server signal software source system tablet technology text tool update upload user variable
    video virus web website wifi window wireless
    """,
    # ---- 学校 / 学习 ----
    """
    answer article author book chapter chemistry class college course degree dictionary education essay exam
    example exercise geography grade grammar history homework knowledge language lesson letter library
    literature mark math mathematics notebook page paper paragraph pen pencil physics poem practice question
    quiz research school science sentence student study subject teacher term test theory title university word
    """,
    # ---- 旅行 / 交通 ----
    """
    airport airline bike boat border bridge bus camp car corner country crossing distance drive driver flight
    guide harbor highway hotel journey kilometer luggage map mile motorcycle mountain passport path pilot plane
    port railway resort road route ship station subway suitcase taxi ticket tour tourist traffic train travel
    trip truck tunnel van vacation vehicle visa village visit walk way
    """,
    # ---- 社会 / 政治 / 法律 ----
    """
    army attack authority battle bomb border citizen court crime criminal culture custom defense democracy
    election enemy freedom government history jail judge justice law lawyer liberty military minister nation
    official parliament peace policy politics prison protest public republic revolution right riot rule senate
    society soldier state strike tax tradition victim violence vote war weapon witness
    """,
    # ---- 情绪 / 抽象 ----
    """
    ability absence accident action activity advice afraid agreement aim amount anger answer anxiety appearance
    argument art attention attitude balance beauty belief benefit blame body calm care chance change character
    choice comfort concern confidence conflict confusion courage danger darkness death decision delight
    difference difficulty direction disappointment doubt dream duty effort emotion energy enjoyment enthusiasm
    envy error event evil excitement excuse experience fact failure faith fear feeling fortune freedom fun future
    gift good grief guilt habit happiness harm hate health heart help history hope idea imagination importance
    interest joy judgement kindness knowledge lack laughter life light loss love luck memory mistake mood
    mystery nature need news noise opportunity pain patience peace pleasure power pride problem progress promise
    purpose quality question reason regret rest result reward risk sadness safety secret sense shame silence
    situation skill sorrow soul spirit strength stress success surprise sympathy talent taste thought trouble
    trust truth understanding value victory view voice war weakness wealth weight wish wonder worry
    """,
    # ---- 形容词（原形）----
    """
    able absent active actual afraid alike alive alone angry annual anxious apparent appropriate available average
    awake aware awful bad bare basic beautiful big bitter black blank blind blue bold bored boring brave brief
    bright broad broken brown busy calm careful careless cheap cheerful chief civil clean clear clever close
    cloudy cold comfortable common complete complex confident cool correct crazy cruel curious current cute damp
    dangerous dark dead deaf dear deep delicious different difficult direct dirty distant double dry dull dumb
    eager early easy economic empty entire equal evil exact excellent excited exciting expensive extra fair
    familiar famous fancy far fast fat federal few fierce final fine firm fit flat foolish foreign formal former
    fortunate free fresh friendly frightened full funny gentle genuine glad global golden good grand grateful
    great green grey guilty happy hard harsh healthy heavy helpful honest horrible hot huge human hungry ideal
    ill immediate important impossible impressive independent individual industrial inner innocent intense
    interesting international joint joyful kind large late lazy legal likely limited little lively local lonely
    long loose loud lovely low lucky mad main major male massive mature mean medical medium mental mere mild
    minor miserable modern moral mysterious narrow nasty national natural naughty near neat necessary negative
    nervous new nice noble normal northern obvious odd official old only open opposite optimistic ordinary
    original other outer obvious painful pale particular patient perfect permanent personal physical plain
    pleasant pleased political poor popular positive possible powerful practical precious precise pregnant
    present previous pretty primary prime private probable professional proper proud public pure quick quiet
    rapid rare raw ready real reasonable recent red regular related religious remote responsible rich right
    rough round rude rural sad safe salty same scared scientific secret secure selfish senior sensible separate
    serious severe shallow sharp short shy sick significant silent silly similar simple sincere single slight
    slim slow small smart smooth social soft solid sorry sour southern special specific splendid stable stale
    standard steady steep sticky stiff still strange strict strong stupid successful sudden sufficient suitable
    sunny super superior sure sweet swift tall tame technical temporary terrible thick thin thirsty thorough
    tight tiny tired total tough traditional true typical ugly unable unconscious unfair unique universal
    unlikely unusual upper upset urban useful useless usual vacant vague valid valuable various vast violent
    visible vital warm weak wealthy weird western wet white whole wide wild willing wise wonderful wooden
    worried worse worst wrong yellow young
    """,
    # ---- 副词 / 连接 ----
    """
    abroad absolutely accidentally actually afterwards almost aloud already also always annually anxiously apart
    apparently approximately around badly barely basically beautifully before behind below beneath besides
    briefly brightly carefully carelessly certainly cheaply clearly closely commonly completely constantly
    correctly currently daily directly easily effectively either else elsewhere entirely equally especially
    eventually exactly extremely fairly finally formally fortunately frankly frequently fully generally gently
    gradually greatly hardly honestly hopefully immediately increasingly indeed indoors instead largely lastly
    lately later likely literally luckily mainly maybe meanwhile merely monthly mostly naturally nearly
    necessarily never nevertheless newly normally obviously occasionally often once only openly originally
    otherwise outdoor outdoors overall particularly perfectly perhaps personally politely possibly practically
    precisely probably properly quickly quietly quite rapidly rarely rather readily really recently regularly
    relatively repeatedly roughly sadly safely scarcely secondly seldom seriously shortly similarly simply
    slightly slowly smoothly sometimes soon specially steadily still strongly suddenly surely thankfully
    therefore thoroughly thus today together tomorrow tonight totally truly typically ultimately unfortunately
    usually utterly very weekly widely wisely yesterday yet
    """,
    # ---- 常见加 -ing/-s 例外（不是派生能还原的）----
    """
    always below business campus chaos class clothes disease glass grass illness kindness lens loss means
    message news office perhaps process progress promise series species status success unless useful various
    witness
    """,
    # ---- 缩写式（撇号词，派生的 's 规则还原不出来）----
    """
    aren't can't couldn't didn't doesn't don't hadn't hasn't haven't he'd he'll he's here's how's i'd i'll i'm
    i've isn't it's let's mustn't she'd she'll she's shouldn't that's there's they'd they'll they're they've
    wasn't we'd we'll we're we've weren't what's where's who's won't wouldn't you'd you'll you're you've
    """,
    # ---- 动词第二组（原形）----
    """
    abandon absorb accompany accuse acquire adapt advance advertise aid alarm alert alter amuse analyze anticipate
    appeal appoint approach arise assemble assert assign associate assure attain authorize await bid boast boost
    bother breed bump capture cast cease chain challenge cheat chop circulate classify cling coach collapse
    communicate commute compel compensate compile complement comprehend compress compromise conceal condemn
    conduct confess confine confront confuse congratulate conquer conserve console constitute construct consult
    consume contact contend contest contrast convey convict cooperate cope correspond counsel crack crawl creep
    criticize crush cultivate curl curse curve cycle dash deceive dedicate defeat delete demonstrate denote
    depart deposit derive descend desert despise detach devote dictate differ digest dine direct disable discard
    discharge disclose discourage disguise dismiss dispatch disperse displace dispose dispute dissolve distinguish
    distribute disturb dive divert dominate drain drift drill drip dump dwell echo edit elevate eliminate embrace
    emerge emphasize enable enclose encounter endanger endure enforce engage enhance enlarge enrich ensure
    entertain entitle equip erase erupt evacuate evaluate evolve exaggerate exceed exclude execute exhibit exit
    expel exploit expose extract fade faint fasten favour feature file filter finance flatten flip flourish
    forecast forge formulate foster frame frown fry fulfil function furnish gaze generate glance glide glimpse
    grasp grieve grip halt handle harm harvest haul hesitate highlight hint hire honour hover impose impress
    imprison incline infer infect inflate inherit initiate inject innovate inspect instruct insult insure
    interfere interpret interrupt intervene invade invest investigate isolate justify kid kidnap lag lecture
    legislate lessen liberate license linger list loan locate loosen lure magnify manufacture march mask master
    mature meditate memorize merge migrate mingle minimize mock modify monitor motivate mount mourn murmur
    mutter narrate navigate negotiate nibble nominate note nourish nurse obey object oblige obscure obstruct
    offset omit oppose oppress optimize outline overlook overtake owe pace paddle parade pardon participate
    patrol peel perceive perch perfect perish persist phone photograph pierce pile pilot pitch plead pledge plot
    plunge poke ponder populate portray pose postpone pound preach precede predict prefer prescribe preserve
    prevail proceed proclaim profess profit prohibit prolong promote prompt propose prosecute prosper protest
    provoke punch pursue puzzle qualify quarrel query quote radiate raid rally rank rate recite reckon reclaim
    recruit recycle refine reform refresh refute regard register regulate rehearse reinforce reject relate relay
    relieve rely remark remedy render renew rent repay repel reproduce require resent reserve reside resign
    resist resolve respect restore restrain restrict resume retain retreat retrieve revise revive reward rhyme
    rinse rip roam roar roast rob rotate rouse row rust sack sacrifice sail salute sample satisfy scale scan
    scare scatter schedule scold scoop scramble scrape scrub seal secure seize sense sentence serve settle
    shatter shelter shift shiver shock shove shrug shuffle sigh signal simplify simulate sketch skip slam slap
    slice slip smash snap snatch soak soar sob soothe spare spark sparkle specialize specify speculate splash
    spit sponsor spray squeeze stab stack stain stamp starve steer stimulate stitch stomp strain strap strive
    stroll stumble stun subscribe substitute subtract sue summon supervise supplement suppress surge surrender
    surround survey suspect suspend sustain swap swear sweat sweep swell swing tackle tangle tap target tease
    tempt terminate terrify testify text thrill thrive tidy tilt tip tolerate toss tow trail transfer transform
    transmit transport trap treasure trim triumph trot tumble twist undergo underline undermine undertake unfold
    unify unload unpack upgrade uphold utilize utter validate value vary violate visualize vow wade wail ward
    warrant weave wed weep weld whip whisper widen wink wire withdraw wither witness worship wreck wrestle wring
    yawn yield zoom
    """,
    # ---- 衣物 / 个人物品 ----
    """
    backpack belt boot bracelet button cap coat collar cotton dress earring fabric fashion glove hat jacket
    jeans jewel jewellery leather necklace pocket purse razor ring scarf shirt shoe silk skirt sleeve sock
    suit sweater tie trousers uniform wallet watch wool wrist
    """,
    # ---- 健康 / 医疗 ----
    """
    ache aspirin bandage calorie cancer clinic cough diet disease doctor drug exercise fever health hospital
    illness infection injury medicine nurse nutrition pain patient pharmacy pill protein recovery rest salt
    sleep surgery sugar symptom therapy treatment vitamin ward wound
    """,
    # ---- 运动 / 休闲 ----
    """
    ball basketball bat bicycle bike boat camp champion championship chess club competition court crowd
    dance diving fan field fishing football game goal golf gym hiking hockey holiday match medal member park
    player race racing referee ride runner sailing score season ski soccer sport stadium swim swimming team
    tennis tournament training victory volleyball walk winner wrestling yoga
    """,
    # ---- 音乐 / 艺术 / 媒体 ----
    """
    actor actress album art artist audience band broadcast camera canvas channel cinema classical comedy
    concert dancing drawing drum exhibition gallery guitar headline hero heroine interview jazz journal
    journalist legend magazine media melody microphone movie museum music musical novel opera orchestra
    paint painting photograph photographer piano picture play poem poetry portrait poster radio report
    reporter rhythm rock scene screen sculpture show singer song stage star story studio talent television
    theater theme thriller tour trailer tune video violin voice
    """,
    # ---- 建筑 / 材料 ----
    """
    brick builder cement concrete construction cottage crane design dome drain elevator entrance factory
    fence foundation hall industrial iron lift lobby marble material metal monument office palace pillar
    pipe plaster plastic platform pole porch roof scaffold site slab steel store temple tile timber tower
    tunnel warehouse wood workshop
    """,
    # ---- 日常物品（补齐高频名词）----
    """
    address arrow award balloon basket bell board branch bucket bullet cage calendar carpet cash chain chart
    check circle coin column compass copy corner cover cross cup cushion diary dollar drawer envelope fan
    flag folder fork frame gift gold handle hook horn hourglass ink jar key knot label ladder lamp lantern
    lid line lock log magnet mail map match mat menu mirror nail needle net note number package page paint
    pan paper parcel pen pencil picture piece pin plate pot powder price rack rail ribbon rod roll rope
    rubber ruler sack seal sheet shell sign silk silver sink sketch sleeve soap spade spoon stamp star
    statue stick stool string switch sword tag tape target thread ticket tool torch toy tray tube umbrella
    valve vase velvet wagon wheel whistle window wire wood wrapper zip
    """,
    # ---- 形容词第二组 ----
    """
    accurate additional adequate advanced aggressive agricultural alternative ancient annual apparent
    artistic ashamed asleep athletic atomic attractive automatic awkward balanced biological blond blunt
    boiling brilliant brutal bulky burning capable capital casual central certain chemical childish
    circular civil classic clumsy coastal collective colonial colourful comic commercial competitive
    complicated conscious conservative consistent constant constitutional contemporary content
    continental continuous contrary convenient conventional copper corporate costly courageous creative
    critical crucial cultural daily dear decent decisive decorative dedicated definite delicate delicious
    democratic dense dependent desperate detailed determined devoted diligent dim diplomatic disabled
    distinct diverse domestic dramatic dual due durable dynamic eastern economic educational effective
    efficient elderly electric electrical elegant eligible emotional endless enormous entertaining
    enthusiastic environmental equal essential eternal ethical everyday evident exact exceptional
    excessive exclusive exotic experimental explicit extinct extra extraordinary extreme facial faithful
    false fatal favourite fearful fellow female fertile fierce figurative financial fiscal flexible fluent
    forbidden formal fortunate fragile frequent frosty frozen fruitful functional fundamental furious
    future general generous giant glorious glossy gorgeous gradual grand greedy grim gross handsome handy
    harsh heavenly helpful heroic hidden historic historical hollow holy hopeless horizontal hostile
    humble humid ideal identical idle illegal immense imperial implicit inadequate incredible independent
    indoor industrial inevitable infamous informal initial inner innocent insane instant intense interior
    internal invisible irregular junior keen lasting latin legendary legitimate lengthy lesser liberal
    literary literal logical lousy loyal lunar luxurious magnetic magnificent manual marine married
    material mature maximum medieval melodic memorable merry messy mighty minimal minimum mixed moderate
    modest moist monetary moral mortal mutual mysterious naked native naval nearby neat negative neutral
    noble noisy notable nuclear numerous objective occasional odd olive opposed organic outdoor outer
    overall overseas pale parallel partial passive past peaceful peculiar petty philosophical plain
    plastic pleasant pleased poetic polite portable potential powerful precious precise pregnant
    preliminary premium prepared presidential previous primary prime primitive principal prior probable
    productive profitable profound progressive provincial psychological pure purple radical rainy random
    rational realistic rebel reluctant remarkable renewable representative republican sacred salty sandy
    scientific seasonal secondary selective sensitive serial severe shallow shiny shiny silent silly
    silver sincere single skilled slight slim slow smart smooth social soft solar solid solitary
    sophisticated sore sound sour southern spare special specific spectacular spiritual splendid steady
    sticky stiff stock straight strategic strict striking strong structural stupid subsequent substantial
    subtle successful sufficient suitable sunny superb superior supreme sure sweet swift symbolic
    systematic technical temporary tender tense terminal thick thin thorough tight tiny tired tolerant
    total tough toxic traditional tragic tremendous tropical typical ugly ultimate unable unconscious
    underground understanding unfair uniform unique universal unlikely unusual upper urban urgent
    useless usual vacant vague valid valuable variable vast verbal vertical violent virtual visible vital
    vivid volatile voluntary vulnerable wealthy weekly weird western wet white whole wide wild willing
    wise wooden worried worthless yellow young
    """,
    # ---- 补：不规则复数 / 无派生规则的特殊词 ----
    """
    analysis basis crisis data criteria emphasis hypothesis media oasis paralysis phenomenon thesis
    """,
    # ---- 补漏：第一轮人工过词表时漏掉的高频词（按常用度抽查出来的）----
    """
    administration agency area behavior billion born break case center church collection color come community
    condition conference congress consumer couple debate despite development discussion east economy edge
    effect environment evidence executive factor figure focus forward front generation ground group growth gun
    half hang happen high impact including information inside institution investment involve issue item left
    level management marriage method middle mission model movement north officer organization part party
    performance period population position product production record relationship response role run security
    seek side south space thing time top type west world markdown
    """,
    # ---- 补漏 2：具体名词类（同样是抽查常用度补的）----
    """
    accent ain't ambulance angel angle ankle appetite applause ash avenue bag bar base bath bench berry bin
    birth biscuit bottom bubble cabin candle captain card castle cattle cave cent chalk chef chocolate clay
    cliff comb cot cow credit crown deer dentist diamond dirt donkey dot dozen elephant feather fig flame
    fur gas goat goose grain hedge hole hood king kite lily lion magic melon mill monkey mud nest nut
    o'clock oven pair parrot pet playground poet pony pool post prize puppy queen rabbit robin rocket rose
    scissors self slave snail spider square squirrel steam straw supper swan tail tent thief thunder tin
    tribe trick trumpet trunk vine volcano wax whichever wing worm y'all yogurt zoo
    """,
    # ---- 补漏 3：形容词 / 动词遗漏项 ----
    """
    abrupt academic acceptable accidental agreeable amazing annoy artificial astonishing attentive bark
    bearing becoming believable beneficial bizarre bleed blessed blush bossy bumpy charming chilly coarse
    colorful compassionate competent concerned confused considerable cooperative crowded damaged defensive
    demanding depressed deserving digital disappointed dizzy doubtful dusty educated eerie embarrassed
    enchanted envious experienced favorite fearless feeble festive filthy fixed flaky flashy fluffy fuzzy
    gigantic given gleaming gloomy graceful groovy grumpy hesitant hopeful icy imaginary impatient
    imperfect inexpensive infinite inquisitive intelligent jolly juicy jumpy living mammoth misty muddy
    needy nifty nosy obedient outgoing outstanding potent puny quirky reflective relaxed relieved rigid
    ripe rival robust romantic rotten scarce scary shabby skinny sleepy slimy smelly smiling sparkling
    spicy spotless squeaky stormy striped stylish sugary tangy tart tasty terrific thankful thoughtful
    thriving tranquil tricky trustworthy unaware uncertain uneven unhappy united vibrant vicious victorious
    wary weary wicked windy witty yummy zany zealous
    """,
]


def main() -> int:
    words = set()
    for sec in SECTIONS:
        for w in sec.split():
            w = w.strip().lower()
            if not w:
                continue
            if not re.fullmatch(r"[a-z]+(?:'[a-z]+)?", w):
                print(f"跳过非法词条：{w!r}", file=sys.stderr)
                continue
            words.add(w)
    out = sorted(words)
    root = Path(__file__).resolve().parent.parent
    target = root / "dict" / "en_common.dic"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
    size = target.stat().st_size
    print(f"写出 {target}：{len(out)} 词 / {size} 字节")
    if not 3000 <= len(out) <= 5000:
        print(f"词条数 {len(out)} 不在 3000-5000，需要调整词源", file=sys.stderr)
        return 1
    if size > 100 * 1024:
        print(f"体积 {size} 超过 100KB", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

