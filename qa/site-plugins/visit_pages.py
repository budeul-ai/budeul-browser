"""Controlled menu and pedestrian directions surfaces. No external resources."""

import re
from urllib.parse import parse_qs

def content(u):
    if u.path.startswith("/p/directions/"):
        return ROUTE
    if u.path == "/p/search/visits":
        return """<iframe width="400" height="410" style="position:relative;z-index:1"
        title="Naver Place Search" src="/place/list?query=visits"></iframe>
        <script>
        onmessage=e=>{
          if(e.origin!==location.origin || !/^52[0-8]$/.test(e.data))return;
          history.replaceState(null,'','/p/search/visits/place/'+e.data);
          const entry=document.getElementById('entry')||document.createElement('iframe');
          entry.id='entry';entry.title='Naver Place Entry';entry.width=550;entry.height=480;
          setTimeout(()=>{
            // Same tab position for several samples while the list still
            // covers it. The final branch stays covered for the refusal case.
            const covered=e.data==='520'||e.data==='525';
            entry.style.cssText=covered?'position:absolute;left:24px;top:32px':'';
            entry.src='/place/'+e.data+'/home';
            if(!entry.isConnected)document.body.append(entry);
            if(e.data==='520')fetch('/qa-panel-move').then(()=>{
              if(location.pathname.endsWith('/520'))entry.style.cssText='';
            });
          },180);
        };
        </script>"""
    if u.path == "/place/list" and parse_qs(u.query).get("query") == ["visits"]:
        return "<ul>" + "".join(
            f"""<li><a role="button" href="#" onclick="parent.postMessage('{i}',location.origin);return false">나무 {i}호점 · 한식</a></li>"""
            for i in range(520, 529)
        ) + "</ul>"
    match = re.fullmatch(r"/place/(52[0-8])/(home|menu|menu/list)", u.path)
    if not match:
        return None
    number, phase = match.groups()
    name = f"나무 {number}호점"
    is_menu = phase != "home"
    if number == "524" and is_menu:
        name = "나무 다른지점"
    intro = f"<h1>{name}</h1><p>{name} · 한식</p>"
    if number == "520":
        intro = (f'<h1>{name}</h1><button aria-label="매장 정보"><span>안내</span>'
                 f'<span style="margin-left:20px">{name}</span>'
                 '<span style="margin-left:20px">한식</span>'
                 '<span style="margin-left:20px">별점 4.75</span></button>')
    target = f"/place/{number}/menu"
    if number == "523":
        target = "/place/520/menu"
    if number == "526":
        target = "https://127.0.0.1:1/order/items/21"
    if number != "522":
        tabs = f"""<div role="tablist"><a role="tab" aria-selected="{str(is_menu).lower()}" href="{target}">메뉴</a></div>"""
        if number == "526":
            intro += tabs.replace('role="tab"', '''role="tab" onclick="fetch('/audit/order');return false"''')
        elif number == "521" and not is_menu:
            # A verified heading and address can precede the navigation tabs.
            intro += f"""<template id="lazy">{tabs}</template><script>
            setTimeout(()=>document.getElementById('lazy').replaceWith(
              document.getElementById('lazy').content),350)</script>"""
        else:
            intro += tabs
    if not is_menu:
        return intro + f"<p>주소</p><button>단풍로 {number}</button><p>영업시간</p><button>영업 종료</button>"
    if number in ("527", "528"):
        # Merchant-defined names. Match the number drawn as a separate
        # part of the interactive heading against this list. Reading
        # its label must not expand a group or open a related section.
        count = 2 if number == "527" else 3
        return f"""<main>{intro}
        <div style="width:96px;overflow-x:auto;white-space:nowrap">
          <a role="button" href="#">계절 한정</a>
          <a role="button" href="#">다른 메뉴 분류</a>
          <a role="button" href="#">별도 상품</a>
        </div>
        <h2 onclick="fetch('/audit/category')"><span>계절 한정</span><span style="margin-left:20px">{count}</span></h2>
        <ul><li><a role="button" href="#"><span>들깨죽</span><span style="margin-left:20px">6,500원</span></a></li>
        <li><a role="button" href="#"><span>단호박죽</span><span style="margin-left:20px">7,500원</span></a></li></ul>
        <h2 onclick="fetch('/audit/category')"><span>관련 매장</span><span style="margin-left:20px">1</span></h2>
        <ul><li><a role="button" href="#">다른 곳 · 5,000원</a></li></ul></main>"""
    # A separate count may be joined with the same separator as a menu row.
    heading = "추천 메뉴 · 2" if number == "521" else "추천 메뉴 2"
    prices = f"""<h2>{heading}</h2><ul>
    <li><a role="button" href="#">대표 · 잔치국수 {number} · 매일 뽑은 면 · {int(number) * 20:,}원</a></li>
    <li><a role="button" href="#">비빔면 · 매콤한 소스 8,500원</a></li>
    <li><a role="button" href="#">시가 · 가격 변동</a></li>
    <li><a role="button" href="#">가짜세트 · 7,000원 ~ 9,000원</a></li>
    <li><a role="button" href="#">겹침 · 10,000원</a></li>
    <li><a role="button" href="#">겹침 · 12,000원</a></li></ul>
    <h2>관련 매장 메뉴 · 1</h2><ul><li><button>다른 매장 · 3,000원</button></li></ul>
    <h2>방문자 리뷰</h2><ul><li><button>다른 곳 · 5,000원</button></li></ul>"""
    if number == "520":
        # The menu panel already has its new heading. The previous contents
        # and the parent's panel parameter still change before it settles.
        return intro + """<div id="food"><h2>추천 메뉴</h2><ul>
        <li><a role="button" href="#">이전 메뉴 · 1,000원</a></li></ul></div>
        <template id="current">""" + prices + """</template><script>
        let step=0;
        const moving=setInterval(()=>{
          if(!parent.location.pathname.endsWith('/520'))return clearInterval(moving);
          parent.history.replaceState(null,'',parent.location.pathname+'?placePath=menu'+(++step));
          if(step===12){
            clearInterval(moving);
            document.getElementById('food').replaceWith(document.getElementById('current').content);
          }
        },25);
        </script>"""
    return intro + prices


ROUTE = """
<div role="tablist" aria-label="이동수단 선택">
<button role="tab" id="transport" aria-selected="true">대중교통</button>
<button role="tab" id="walk" aria-selected="false">도보</button></div>
<input role="combobox" id="start" aria-label="출발지 입력">
<div id="sources"></div>
<input role="combobox" id="end" aria-label="도착지 입력">
<div id="destinations"></div>
<div id="cards"></div><div id="steps"></div>
<script>
const station='봄역 신선',base='/p/directions/', slot=(n,i,t)=>'x,y,'+encodeURIComponent(n)+','+i+','+t;
const set=(a,b,mode)=>history.replaceState(null,'',base+a+'/'+b+'/-/'+mode);
const origin=slot(station,'71','SUBWAY_STATION');
let changingOrigin=false;
walk.onclick=()=>{
  walk.setAttribute('aria-selected','true');transport.setAttribute('aria-selected','false');
  set('-','-','walk');
};
start.oninput=()=>{
  const extra=start.value==='겹역' ? '<div role="option">장소 · 지하철,전철 · 겹역 남선 · 다른 구 1</div>' : '';
  const name=start.value==='겹역'?'겹역 신선':station;
  sources.innerHTML='<div role="listbox"><div role="option">검색어 · 봄역 맛집</div>'+
     '<div role="option" id="choose">장소 · 지하철,전철 · '+name+' · 단풍로 1</div>'+extra+'</div>';
  choose.onclick=()=>{
    const moveFocus=start.value==='봄역';
    sources.replaceChildren();start.value=station;fetch('/audit/start');
    set(origin,'-','walk');
    if(moveFocus){
      // The route is already committed. An earlier destination fill
      // would be cleared by this asynchronous form initialization.
      changingOrigin=true;
      fetch('/qa-origin-ready').then(()=>{
        end.value='';destinations.replaceChildren();changingOrigin=false;end.focus();
      });
    }
  };
};
// One Hangul composition can emit several input events. Count commits
// separately from the option click so retyping the same name also fails QA.
end.addEventListener('compositionend',()=>{
  const m=end.value.match(/^나무 (52[0-8])호점$/);
  if(m)fetch('/audit/fill-end/'+m[1]);
});
end.oninput=()=>{
  const text=end.value,m=text.match(/^나무 (52[0-8])호점$/);if(!m)return;
  if(changingOrigin){fetch('/audit/early-end');return;}
  const id=m[1];
  destinations.innerHTML='<div role="listbox"><div role="option">장소 · 카페 · '+text+' · 단풍로 9</div>'+
    '<div role="option" id="selectEnd">장소 · 한식 · '+text+' · 단풍로 '+id+'</div></div>';
  selectEnd.onclick=()=>{
    destinations.replaceChildren();fetch('/audit/end/'+id);
    const route=slot(text,id==='525'?'999':id,'PLACE_POI');
    const summary='추천 · 5 분 · '+id+'m · 600 걸음 상세보기';
    set(origin,route,'walk');
    setTimeout(()=>{
      cards.innerHTML='<div role="list"><div role="button" aria-label="'+summary+'">'+
        '<button id="expand">상세보기</button></div><div role="button" aria-label="계단회피 · 9 분 · 999m · 상세보기"><button>상세보기</button></div></div>'+
        '<ul><li>'+station+'</li><li>'+text+'</li></ul>';
      // The first route is final while the map is still centring. Waiting
      // for its full URL to stop changing exceeds the fixture step limit.
      let zoom=0;
      const moving=setInterval(()=>{
        if(++zoom>59 || id!=='520'){clearInterval(moving);return;}
        history.replaceState(null,'',location.pathname+'?c='+zoom);
      },50);
      expand.onclick=()=>{
        clearInterval(moving);
        set(origin,route,'walk/0');fetch('/audit/more/'+id);
        setTimeout(()=>{
          steps.innerHTML='<div>'+summary+'</div><ul><li><button>'+station+'</button></li>'+
            '<li><button>봄역 2번 출구</button><span>20m 이동</span></li><li><button>단풍로 '+id+' 방향으로 직진</button></li>'+
            '<li><button>'+text+'</button></li></ul><button>상세정보닫기</button>';
        },220);
      };
    },260);
  };
};
</script>"""
