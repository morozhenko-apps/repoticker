import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {validateR2Receipt,deletePublishedArtifacts as deleteExactArtifacts} from "../scripts/cleanup-published-artifacts.mjs";

const BASE = "https://download.morozhenko.com/dist/RepoTicker/";
const HASH = "a".repeat(64);
const COMMIT = "b".repeat(40);
const expectedIds = {"repoticker-linux":101,"repoticker-windows":102,"repoticker-manifest":103};
const deletePublishedArtifacts = (receipt, token, request) =>
  deleteExactArtifacts(receipt, token, request, expectedIds);
// Mirror the exact receipt file lists emitted by r2_release.py.
const filesFor = (name, ext) => {
  if (name === "repoticker-linux") return [
    "linux/repoticker_0.1.0_amd64.deb",
    "linux/repoticker_0.1.0_amd64.deb.sha256",
    "linux/RepoTicker-0.1.0-linux-x64.AppImage",
    "linux/RepoTicker-0.1.0-linux-x64.AppImage.sha256",
    "linux/RepoTicker-0.1.0-linux-x64.tar.gz",
    "linux/RepoTicker-0.1.0-linux-x64.tar.gz.sha256",
    "linux/repoticker-0.1.0-1.x86_64.rpm",
    "linux/repoticker-0.1.0-1.x86_64.rpm.sha256"
  ];
  if (name === "repoticker-windows") return [
    "windows/RepoTicker-Setup-0.1.0-win-x64.exe",
    "windows/RepoTicker-Setup-0.1.0-win-x64.exe.sha256"
  ];
  return [name + ext];
};
const record = (name, run_id, ext) => ({
  name,run_id,files:filesFor(name,ext).map(relative => ({
    url:BASE + relative,sha256:HASH,readback_sha256:HASH,
    size:12345,readback_size:12345,readback_status:200
  }))
});
const receipt = () => ({
  schema:1,product:"RepoTicker",version:"0.1.0",commit:COMMIT,
  base_url:"https://download.morozhenko.com/dist/RepoTicker/",
  latest:{url:BASE+"latest.json",sha256:HASH,readback_sha256:HASH,
    size:12345,readback_size:12345,readback_status:200},
  artifacts:[
    record("repoticker-linux",51,".deb"),
    record("repoticker-windows",51,".exe")
  ]
});

test("Given_a_release_When_cleanup_requires_verified_public_R2_receipt_before_any_network_call_Then_cleanup_contract_holds", async () => {
  validateR2Receipt(receipt());
  for (const invalid of [
    {...receipt(),artifacts:[]},
    {...receipt(),base_url:"https://download.morozhenko.com/dist/OtherProduct/"},
    {...receipt(),commit:"bad"},
    {...receipt(),artifacts:[receipt().artifacts[0],receipt().artifacts[0]]},
    {...receipt(),artifacts:[receipt().artifacts[0],record("repoticker-release",51,".exe")]},
    {...receipt(),artifacts:[receipt().artifacts[0],{...receipt().artifacts[1],
      files:[{...receipt().artifacts[1].files[0],readback_sha256:"f".repeat(64)}]}]}
  ]) {
    let called=false;
    await assert.rejects(deletePublishedArtifacts(invalid,"token",()=>{
      called=true;throw Error("network");
    }));
    assert.equal(called,false);
  }
});

test("Given_a_release_When_cleanup_cannot_delete_source_archives_unless_final_latest.json_is_verified_Then_cleanup_contract_holds",async()=>{
  for(const [name,mutate] of [
    ["missing",r=>delete r.latest],
    ["foreign-pointer",r=>r.latest.url=BASE+"windows/latest.json"],
    ["truncated",r=>r.latest.readback_size--],
    ["tampered",r=>r.latest.readback_sha256="f".repeat(64)],
    ["failed-http",r=>r.latest.readback_status=404]
  ]) {
    const input=receipt();
    mutate(input);
    let invoked=0;
    await assert.rejects(deletePublishedArtifacts(
      input,"offline-test-token",async()=>{invoked++;throw Error("unexpected");}
    ),/final latest\.json/,name);
    assert.equal(invoked,0,name+": no GitHub requests");
  }
});

test("Given_a_release_When_cleanup_deletes_only_matching_artifacts_and_independently_confirms_removal_Then_cleanup_contract_holds", async () => {
  const items = new Map([
    [51,[{id:101,name:"repoticker-linux",workflow_run:{id:51,head_sha:COMMIT}},
      {id:111,name:"unrelated-build",workflow_run:{id:51,head_sha:COMMIT}},
      {id:102,name:"repoticker-windows",workflow_run:{id:51,head_sha:COMMIT}},
      {id:103,name:"repoticker-manifest",workflow_run:{id:51,head_sha:COMMIT}}]]
  ]);
  const deleted=[];
  const request=async (url,options={})=>{
    const list=url.match(/\/actions\/runs\/(\d+)\/artifacts\?/);
    if(list)return {status:200,json:async()=>({artifacts:items.get(Number(list[1]))})};
    const del=url.match(/\/actions\/artifacts\/(\d+)$/);
    assert.ok(del);
    const id=Number(del[1]);
    if (options.method === "GET") {
      assert.equal(options.redirect,"error");
      assert.equal(options.cache,"no-store");
      assert.ok([101,102,103].includes(id),"confirm only a frozen transfer ID");
      assert.ok(!items.get(51).some(a=>a.id===id),"exact artifact is absent");
      return {status:404};
    }
    assert.equal(options.method,"DELETE");
    assert.equal(options.redirect,"error");
    deleted.push(id);
    for(const [run,arr] of items) items.set(run,arr.filter(a=>a.id!==id));
    return {status:204};
  };
  assert.equal(await deletePublishedArtifacts(receipt(),"token",request),3);
  assert.deepEqual(deleted,[101,102,103]);
  assert.equal(items.get(51).length,1,"unrelated artifacts untouched");
  assert.equal(await deletePublishedArtifacts(receipt(),"token",request),0);
});

test("Given_a_release_When_foreign_commit_SHA_refuses_deletion_Then_cleanup_contract_holds", async () => {
  let deleted=false;
  const request=async (url,options={})=>{
    if(options.method==="DELETE")deleted=true;
    return {status:200,json:async()=>({artifacts:[{
      id:101,name:"repoticker-linux",
      workflow_run:{id:51,head_sha:"f".repeat(40)}
    }]})};
  };
  await assert.rejects(deletePublishedArtifacts(receipt(),"token",request),/different build/);
  assert.equal(deleted,false);
});



test("Given_a_release_When_Mode_B_missing_or_malformed_publication_receipts_never_trigger_GitHub_DELETE_Then_cleanup_contract_holds",async()=>{
  const invalidFiles=[
    {...receipt(),artifacts:[receipt().artifacts[0],{
      ...receipt().artifacts[1],files:[]
    }]},
    {...receipt(),artifacts:[receipt().artifacts[0],{
      ...receipt().artifacts[1],files:[{
        ...receipt().artifacts[1].files[0],readback_status:404
      }]
    }]},
    {...receipt(),artifacts:[receipt().artifacts[0],{
      ...receipt().artifacts[1],files:[{
        ...receipt().artifacts[1].files[0],readback_size:12344
      }]
    }]},
    {...receipt(),artifacts:[receipt().artifacts[0],{
      ...receipt().artifacts[1],files:[{
        ...receipt().artifacts[1].files[0],
        url:"https://evil.example/release.exe"
      }]
    }]},
    {...receipt(),artifacts:[receipt().artifacts[0],{
      ...receipt().artifacts[1],files:[{
        ...receipt().artifacts[1].files[0],sha256:"invalid"
      }]
    }]},
    {...receipt(),artifacts:[receipt().artifacts[0],{
      ...receipt().artifacts[1],run_id:0
    }]},
  ];
  for(const invalid of invalidFiles) {
    let calls=0;
    await assert.rejects(
      deletePublishedArtifacts(invalid,"test-only-token",()=>{calls++;throw Error("network forbidden");})
    );
    assert.equal(calls,0,"no network call before receipt validation");
  }
});

test("Given_a_release_When_Mode_B_GitHub_artifact_listing_errors_and_ambiguous_matches_block_cleanup_Then_cleanup_contract_holds",async()=>{
  const scenarios=[
    {status:403,data:{artifacts:[]},message:/Could not list/},
    {status:200,data:{artifacts:null},message:/Malformed/},
    {status:200,data:{artifacts:Array.from({length:101},(_,id)=>({id}))},message:/Malformed/},
    {status:200,data:{artifacts:[
      {id:11,name:"repoticker-linux",workflow_run:{id:51,head_sha:COMMIT}},
      {id:12,name:"repoticker-linux",workflow_run:{id:51,head_sha:COMMIT}}
    ]},message:/Ambiguous/},
  ];
  for(const scenario of scenarios){
    let deleted=false;
    const request=async (_url,options={})=>{
      if(options.method==="DELETE")deleted=true;
      return {status:scenario.status,json:async()=>scenario.data};
    };
    await assert.rejects(
      deletePublishedArtifacts(receipt(),"test-only-token",request),scenario.message
    );
    assert.equal(deleted,false,"never delete after unverified GitHub listing");
  }
});

test("Given_a_release_When_Mode_B_failed_delete_and_failed_post-delete_confirmation_cannot_report_completion_Then_cleanup_contract_holds",async()=>{
  const artifact={id:101,name:"repoticker-linux",
    workflow_run:{id:51,head_sha:COMMIT}};
  for(const failure of ["delete-fails","direct-present","direct-forbidden","direct-redirect","direct-unavailable"]) {
    let calls=0;
    const request=async(url,options={})=>{
      calls++;
      if(options.method==="DELETE")
        return {status:failure==="delete-fails"?503:204};
      if(url.includes("/runs/51/"))
        return {status:200,json:async()=>({artifacts:[artifact]})};
      assert.equal(options.method,"GET");
      if (!url.endsWith("/101")) return {status:404};
      return {status:{"direct-present":200,"direct-forbidden":403,"direct-redirect":302,"direct-unavailable":503}[failure]};
    };
    await assert.rejects(
      deletePublishedArtifacts(receipt(),"test-only-token",request),
      failure==="delete-fails"?/cleanup failed/:/absence is unconfirmed/
    );
    assert.equal(calls,failure==="delete-fails"?4:5,"stop at first unresolved request");
  }
});

test("Given_a_release_When_Mode_B_cleanup_with_no_credentials_or_missing_archived_runs_must_fail_closed_or_be_idempotent_Then_cleanup_contract_holds",async()=>{
  let calls=0;
  await assert.rejects(deletePublishedArtifacts(receipt(),"",()=>{calls++;}),/Missing Actions-write/);
  assert.equal(calls,0);
  const request=async(url,options={})=>url.includes("/runs/51/")
    ? {status:200,json:async()=>({artifacts:[]})}
    : {status:options.method==="GET"?404:500};
  assert.equal(await deletePublishedArtifacts(receipt(),"test-only-token",request),0);
});

test("Given_a_release_When_Mode_B_complete_platform_receipts_reject_wrong_file_sets_before_any_GitHub_request_Then_cleanup_contract_holds",async()=>{
  validateR2Receipt(receipt());
  const rejected=[
    ...receipt().artifacts.flatMap((artifact,index)=>artifact.files.map((file,fileIndex)=>
      ["missing "+file.url.split("/").pop(),r=>r.artifacts[index].files.splice(fileIndex,1)])),
    ["missing Linux checksum",r=>r.artifacts[0].files.pop()],
    ["missing Windows executable",r=>r.artifacts[1].files.shift()],
    ["duplicated Linux entry",r=>r.artifacts[0].files[3].url=r.artifacts[0].files[0].url],
    ["Linux artifact with Windows URL",r=>r.artifacts[0].files[0].url=r.artifacts[1].files[0].url],
    ["Windows artifact with Linux URL",r=>r.artifacts[1].files[0].url=r.artifacts[0].files[0].url],
    ["unexpected extra package",r=>r.artifacts[1].files.push({...r.artifacts[1].files[0],url:BASE+"windows/other.exe"})],
    ["different version",r=>r.artifacts[1].files[0].url=
      r.artifacts[1].files[0].url.replace("0.1.0-win","0.1.1-win")],
    ["query string",r=>r.artifacts[0].files[0].url+="?download=1"],
    ["URL fragment",r=>r.artifacts[0].files[0].url+="#fragment"],
    ["user information",r=>r.artifacts[0].files[0].url=
      r.artifacts[0].files[0].url.replace("https://","https://user@")],
    ["alternate port",r=>r.artifacts[0].files[0].url=
      r.artifacts[0].files[0].url.replace(".com/",".com:8443/")],
    ["encoded filename",r=>r.artifacts[0].files[0].url=
      r.artifacts[0].files[0].url.replace("repoticker_","%63fvigil_")],
    ["path traversal",r=>r.artifacts[0].files[0].url=
      r.artifacts[0].files[0].url.replace("/linux/","/linux/../windows/")],
    ["wrong file extension",r=>r.artifacts[1].files[0].url+=".zip"],
  ];
  for(const [label,mutate] of rejected){
    const corrupted=structuredClone(receipt());
    mutate(corrupted);
    let requests=0;
    await assert.rejects(deletePublishedArtifacts(
      corrupted,"test-only-credential",async()=>{requests++;throw Error("forbidden");}
    ),/Incomplete or mismatched RepoTicker R2 platform receipt/,label);
    assert.equal(requests,0,label+": malformed receipt must never access GitHub");
  }
});

test("Given_a_release_When_Mode_B_mixed-run_receipt_cannot_authorize_cleanup_of_either_archive_Then_cleanup_contract_holds",async()=>{
  const bad=structuredClone(receipt());
  bad.artifacts[1].run_id=52;
  let calls=0;
  await assert.rejects(deletePublishedArtifacts(
    bad,"test-only-token",()=>{calls++;throw Error("network forbidden");}
  ),/same source run/);
  assert.equal(calls,0);
});

test("Given_a_release_When_Mode_B_verify_both_archive_provenances_before_deleting_either_Then_cleanup_contract_holds",async()=>{
  const scenarios=[
    ["foreign second commit",
      {id:102,name:"repoticker-windows",
        workflow_run:{id:51,head_sha:"f".repeat(40)}},/different build/],
    ["duplicate second archive",
      {id:102,name:"repoticker-windows",
        workflow_run:{id:51,head_sha:COMMIT}},/Ambiguous/],
    ["malformed second archive identity",
      {id:0,name:"repoticker-windows",
        workflow_run:{id:51,head_sha:COMMIT}},/different build/]
  ];
  for(const [name,second,expectedError] of scenarios){
    const artifacts=[
      {id:101,name:"repoticker-linux",
        workflow_run:{id:51,head_sha:COMMIT}},
      second
    ];
    if(name==="duplicate second archive")
      artifacts.push({...second,id:103});
    const deleted=[];
    let listingCalls=0;
    const request=async(url,options={})=>{
      if(options.method==="DELETE"){
        const id=Number(url.match(/\/artifacts\/(\d+)$/)?.[1]);
        deleted.push(id);
        const pos=artifacts.findIndex(a=>a.id===id);
        if(pos>=0)artifacts.splice(pos,1);
        return {status:204};
      }
      listingCalls++;
      assert.match(url,/\/actions\/runs\/51\/artifacts\?/);
      return {status:200,json:async()=>({artifacts:[...artifacts]})};
    };
    await assert.rejects(
      deletePublishedArtifacts(receipt(),"test-only-token",request),
      expectedError,name
    );
    assert.deepEqual(deleted,[],name+": never delete Linux before inspecting Windows");
    assert.equal(listingCalls,1,name+": fetch both records in a single read-only preflight");
  }
});

test("Given_a_release_When_Mode_B_same_archive_ID_reused_for_two_distinct_platform_names_must_not_delete_Then_cleanup_contract_holds",async()=>{
  const artifacts=[
    {id:101,name:"repoticker-linux",
      workflow_run:{id:51,head_sha:COMMIT}},
    {id:101,name:"repoticker-windows",
      workflow_run:{id:51,head_sha:COMMIT}}
  ];
  let deletes=0;
  let lists=0;
  const request=async(url,options={})=>{
    if(options.method==="DELETE"){deletes++;return {status:204};}
    lists++;
    assert.match(url,/\/actions\/runs\/51\/artifacts\?/);
    return {status:200,json:async()=>({artifacts})};
  };
  await assert.rejects(
    deletePublishedArtifacts(receipt(),"test-only-token",request),/Ambiguous/
  );
  assert.equal(lists,1,"one read-only inventory for both platforms");
  assert.equal(deletes,0,"a duplicated ID must never authorize cleanup");
});

test("Exact transfer IDs reject substituted or renamed archives before deletion", async () => {
  for (const artifacts of [
    [{id:103,name:"repoticker-linux",workflow_run:{id:51,head_sha:COMMIT}}],
    [{id:101,name:"unrelated-build",workflow_run:{id:51,head_sha:COMMIT}}],
    [{id:101,name:"repoticker-linux",workflow_run:{id:51,head_sha:COMMIT}},
     {id:104,name:"repoticker-windows",workflow_run:{id:51,head_sha:COMMIT}}],
  ]) {
    let deletes = 0;
    const request = async (_url, options={}) => {
      if (options.method === "DELETE") deletes++;
      return {status:200,json:async()=>({artifacts})};
    };
    await assert.rejects(deletePublishedArtifacts(receipt(),"token",request),/identity mismatch/);
    assert.equal(deletes,0);
  }
});

test("Missing or duplicate exact transfer IDs cannot authorize cleanup", async () => {
  for (const ids of [undefined, {}, {"repoticker-linux":101,"repoticker-windows":101}]) {
    let calls=0;
    await assert.rejects(deleteExactArtifacts(receipt(),"token",async()=>{calls++;},ids),
      /exact transfer artifact IDs/);
    assert.equal(calls,0);
  }
});

test("Manifest identity is checked before any cleanup", async () => {
  for (const manifest of [
    {id:104,name:"repoticker-manifest",workflow_run:{id:51,head_sha:COMMIT}},
    {id:103,name:"repoticker-manifest",workflow_run:{id:51,head_sha:"f".repeat(40)}},
    {id:103,name:"unrelated",workflow_run:{id:51,head_sha:COMMIT}},
  ]) {
    let deletes=0;
    const request=async (_url, options={})=>{
      if(options.method==="DELETE")deletes++;
      return {status:200,json:async()=>({artifacts:[
        {id:101,name:"repoticker-linux",workflow_run:{id:51,head_sha:COMMIT}},manifest
      ]})};
    };
    await assert.rejects(deletePublishedArtifacts(receipt(),"token",request),/identity mismatch|different build/);
    assert.equal(deletes,0);
  }
});

const ownedArtifact=(name,id)=>({id,name,workflow_run:{id:51,head_sha:COMMIT}});
const ownedLinux=()=>ownedArtifact("repoticker-linux",101);
const ownedWindows=()=>ownedArtifact("repoticker-windows",102);
const ownedManifest=()=>ownedArtifact("repoticker-manifest",103);

test("Given_StaleRunListing_When_ExactIdsAreAbsent_Then_ConfirmCleanupWithoutRetryingDelete",async()=>{
  const listing=[ownedLinux(),ownedWindows(),ownedManifest(),ownedArtifact("unrelated",111)];
  const calls=[];
  const request=async(url,options={})=>{
    if(url.includes("/runs/51/")){
      calls.push("LIST");
      return {status:200,json:async()=>({artifacts:listing})};
    }
    const id=Number(url.match(/\/actions\/artifacts\/(\d+)$/)?.[1]);
    calls.push(options.method+" "+id);
    assert.equal(options.redirect,"error");
    assert.ok([101,102,103].includes(id),"never access unrelated IDs");
    return {status:options.method==="DELETE"?(id===102?404:204):404};
  };
  assert.equal(await deletePublishedArtifacts(receipt(),"test-only-token",request),2);
  assert.deepEqual(calls,["LIST","DELETE 101","GET 101","DELETE 102","GET 102","DELETE 103","GET 103","LIST"]);
});

test("Given_FinalListingHasMismatchedIdentity_When_CleanupRuns_Then_FailsClosed",async()=>{
  const scenarios=[
    ["renamed confirmed ID",[ownedArtifact("unrelated",101)],/identity mismatch/],
    ["replacement ID",[ownedArtifact("repoticker-linux",104)],/identity mismatch/],
    ["foreign source revision",[{...ownedLinux(),workflow_run:{id:51,head_sha:"f".repeat(40)}}],/different build/],
    ["foreign source run",[{...ownedLinux(),workflow_run:{id:52,head_sha:COMMIT}}],/different build/],
    ["duplicate final row",[ownedLinux(),ownedLinux()],/Ambiguous/],
  ];
  for(const [label,finalListing,error] of scenarios){
    const calls=[];
    let lists=0;
    const request=async(url,options={})=>{
      if(url.includes("/runs/51/")){
        calls.push("LIST");
        return {status:200,json:async()=>({artifacts:++lists===1?[ownedLinux()]:finalListing})};
      }
      const id=Number(url.match(/\/actions\/artifacts\/(\d+)$/)?.[1]);
      calls.push(options.method+" "+id);
      return {status:options.method==="DELETE"?204:404};
    };
    await assert.rejects(deletePublishedArtifacts(receipt(),"test-only-token",request),error,label);
    assert.deepEqual(calls,["LIST","GET 102","GET 103","DELETE 101","GET 101","LIST"],label);
  }
});

test("Given_AlreadyAbsentArtifacts_When_FinalListingHasOnlyUnrelatedRows_Then_IdempotentWithoutDelete",async()=>{
  const calls=[];
  const request=async(url,options={})=>{
    assert.notEqual(options.method,"DELETE");
    if(url.includes("/runs/51/")){
      calls.push("LIST");
      return {status:200,json:async()=>({artifacts:[ownedArtifact("unrelated",111)]})};
    }
    const id=Number(url.match(/\/actions\/artifacts\/(\d+)$/)?.[1]);
    calls.push(options.method+" "+id);
    assert.equal(options.cache,"no-store");
    return {status:404};
  };
  assert.equal(await deletePublishedArtifacts(receipt(),"test-only-token",request),0);
  assert.deepEqual(calls,["LIST","GET 101","GET 102","GET 103","LIST"]);
});

test("Given_MissingExactIdInInitialListing_When_DirectAbsenceUnconfirmed_Then_NeverDelete",async()=>{
  for (const [missingName,missingId] of Object.entries(expectedIds)) {
    for (const status of [200,403,302,503]) {
      const inventory=[ownedLinux(),ownedWindows(),ownedManifest()].filter(a=>a.name!==missingName);
      const calls=[];
      const request=async(url,options={})=>{
        if(url.includes("/runs/51/")){
          calls.push("LIST");
          return {status:200,json:async()=>({artifacts:inventory})};
        }
        const id=Number(url.match(/\/actions\/artifacts\/(\d+)$/)?.[1]);
        calls.push(options.method+" "+id);
        assert.equal(options.cache,"no-store");
        assert.equal(options.redirect,"error");
        return {status};
      };
      await assert.rejects(deletePublishedArtifacts(receipt(),"test-only-token",request),/absence is unconfirmed/);
      assert.deepEqual(calls,["LIST","GET "+missingId],missingName+" "+status);
    }
  }
});

test("Given_MissingExactIdIsDirect404_When_OtherTransfersRemain_Then_DeleteOnlyPresentIds",async()=>{
  for (const [missingName,missingId] of Object.entries(expectedIds)) {
    const staleListing=[ownedLinux(),ownedWindows(),ownedManifest()];
    const initial=staleListing.filter(a=>a.name!==missingName);
    const calls=[];
    let lists=0;
    const request=async(url,options={})=>{
      if(url.includes("/runs/51/")){
        calls.push("LIST");
        return {status:200,json:async()=>({artifacts:++lists===1?initial:staleListing})};
      }
      const id=Number(url.match(/\/actions\/artifacts\/(\d+)$/)?.[1]);
      calls.push(options.method+" "+id);
      assert.equal(options.redirect,"error");
      if(options.method==="GET") {
        assert.equal(options.cache,"no-store");
        return {status:404};
      }
      return {status:204};
    };
    assert.equal(await deletePublishedArtifacts(receipt(),"test-only-token",request),2);
    assert.deepEqual(calls,["LIST","GET "+missingId,
      ...initial.flatMap(a=>["DELETE "+a.id,"GET "+a.id]),"LIST"]);
  }
});
